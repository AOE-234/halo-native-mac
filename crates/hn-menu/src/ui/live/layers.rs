//! The painter owns the bitmap recipes. Only immutable pixels and numbers
//! travel to the window. Thumb positions are sampled again at presentation.
use super::*;
use crate::{
    Room, ScreenPage, Zone,
    ui::{
        BoardScale,
        bitmap::{Texture, layer_raster},
    },
};
use objc2::rc::Retained;
use objc2_quartz_core::{CALayer, CATransaction};
use std::cell::{Cell, RefCell};

#[derive(Clone, Default)]
struct Part {
    pixels: RefCell<Option<Texture>>,
    rect: Cell<Rect>,
    crop: Cell<Option<Rect>>,
    alpha: Cell<Option<f64>>,
}
fn place(part: &Part, rect: Rect) {
    part.rect.set(rect)
}
fn show(part: &Part, alpha: f64) {
    part.alpha.set(Some(alpha.clamp(0., 1.)))
}
fn texture(part: &Part, area: Rect, k: f64, paint: impl FnMut()) -> bool {
    let Some(image) = layer_raster(area, k, paint) else {
        return false;
    };
    part.pixels.replace(Some(image));
    true
}
pub(in crate::ui) fn assign(layer: &CALayer, pixels: &Texture) {
    let contents = pixels.contents();
    // SAFETY: only the two immutable objects supplied by Texture are ever
    // installed in these private layers. Core Animation retains the object.
    unsafe {
        if layer
            .contents()
            .as_deref()
            .is_none_or(|old| !std::ptr::eq(old, contents))
        {
            layer.setContents(Some(contents));
        }
    }
}
// Keep the decoded photograph as a source for the stick cutouts.
fn photo(art: &Artwork, key: &str) -> Option<super::super::bitmap::Image> {
    let image = art.image(key)?;
    // SAFETY: no proposed rect, reference context or hints. The returned
    // snapshot remains retained when the original leaves the NSImage cache.
    unsafe { image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None) }
        .map(super::super::bitmap::Image)
}

#[derive(Clone)]
struct Stick {
    socket: Part,
    cap: Part,
}
#[derive(Clone)]
pub(in crate::ui) struct Card {
    luminous: Part,
    light: Part,
    focus: Part,
    shade: Part,
    body: Part,
    triggers: Part,
    keys: Part,
    sticks: [Stick; 2],
    last_keys: ([u16; 16], [u16; 16]),
    last_pull: Option<(u8, u8)>,
    base: Rect,
    shell: Rect,
    k: f64,
}
impl Card {
    fn new(art: &Artwork, room: &Room, i: usize, scale: BoardScale, ratio: f64) -> Option<Self> {
        let cards = &room.cards;
        let e = &cards.devices[i];
        let rig = rig(e.device.kind());
        let small = if cards.count > 2 { 1. } else { 0. };
        let base = if room.inspecting() {
            settings::HERO
        } else {
            r(
                688. + 408. * (i % 2) as f64,
                298. + 244. * (i / 2) as f64,
                392,
                mix(470., 226., small),
            )
        };
        let area = if room.inspecting() {
            base
        } else {
            cards.pad_area(i, small)
        };
        let shell = rig.bounds(area);

        let luminous = Part::default();
        let light = Part::default();
        let density = scale.factor * ratio;
        let focus = Part::default();
        if !room.inspecting() {
            place(&focus, scale.rect(base));
            if !texture(&focus, base, density, || {
                stroke(base, INK, 14., 5.83);
                stroke(base, GOLD, 14., 3.33);
            }) {
                return None;
            }
            let mut still = cards.clone();
            still.devices[i].device.pad = Default::default();
            if e.joined {
                still.devices[i].joined_age = 65;
            }
            for (layer, pulse) in [(&luminous, 0), (&light, 15)] {
                still.devices[i].pulse = pulse;
                let region = base.inset(-34.);
                place(layer, scale.rect(region));
                if !texture(layer, region, density, || {
                    still.tile(art, i, base, area, small, (false, false));
                    if room.plan.rule().team && cards.seats > 1 && i < cards.seats {
                        let side = if room.plan.team_order(cards.seats).as_bytes()[i] == b'0' {
                            "Red"
                        } else {
                            "Blue"
                        };
                        label(
                            side,
                            r(base.x + 20., base.y + 14., 94, 32),
                            bright(24),
                            TEXT,
                        );
                    }
                }) {
                    return None;
                }
            }
        }
        let w = rig.size.0;
        let h = rig.size.1;
        let k = shell.width / w;
        let factor = density * k;
        let transform = |region: Rect| {
            scale.rect(r(
                shell.x + k * region.x,
                shell.y + k * region.y,
                k * region.width,
                k * region.height,
            ))
        };
        let shade = Part::default();
        let region = r(-108, -108, w + 216., h + 216.);
        place(&shade, transform(region));
        if let Some(shadow) = photo(art, &format!("shade-{}", rig.asset)) {
            shade.pixels.replace(Some(Texture::photo(&shadow)));
            shade.crop.set(Some(r(
                180. / (w + 576.),
                180. / (h + 576.),
                region.width / (w + 576.),
                region.height / (h + 576.),
            )));
        }
        let triggers = Part::default();
        place(&triggers, transform(r(-65, -120, w + 130., 224)));
        let body = Part::default();
        place(&body, scale.rect(shell));
        let key = if rig.asset == "ps-cut" && e.joined && i == 1 {
            "dualsense-red"
        } else {
            rig.asset
        };
        let shell_photo = photo(art, key)?;
        body.pixels.replace(Some(Texture::photo(&shell_photo)));
        let mut ok = true;
        let sticks = rig.sticks.map(|(x, y)| {
            let socket = Part::default();
            let cap = Part::default();
            let rad = rig.radius;
            let region = r(x - rad * 2., y - rad * 2., 4. * rad, 4. * rad);
            place(&socket, transform(region));
            ok &= texture(&socket, region, factor, || {
                pad::halo(art, x, y, rad * 1.25, e.light(), 0.86);
                dot(x, y, rad * 2.19, rgb(0x090f18));
                pad::rim(x, y, rad * 1.13, rgb(e.light()), 5.);
            });
            let region = r(x - rad - 5., y - rad - 5., 2. * rad + 10., 2. * rad + 10.);
            ok &= texture(&cap, region, factor, || {
                {
                    let _save = clip(region, 0.);
                    oval(x, y, rad);
                    shell_photo.paint(r(0, 0, w, h));
                }
                pad::rim(x, y, rad, rgb(e.light()), 4.);
                dot(x, y, rad * 1.58, rgb(e.light()).alpha(0.18));
            });
            Stick { socket, cap }
        });
        let keys = Part::default();
        place(&keys, transform(region));
        if !ok {
            return None;
        }
        Some(Self {
            luminous,
            shade,
            body,
            light,
            focus,
            triggers,
            keys,
            sticks,
            last_keys: ([u16::MAX; 16], [0; 16]),
            last_pull: None,
            base: scale.rect(base),
            shell: scale.rect(shell),
            k: factor,
        })
    }

    fn paint(&mut self, art: &Artwork, e: &Echo) -> bool {
        let rig = rig(e.device.kind());
        let (w, h) = rig.size;
        let p = e.device.pad;
        let pull = (p.left_trigger, p.right_trigger);
        if self.last_pull != Some(pull) {
            if !texture(&self.triggers, r(-65, -120, w + 130., 224), self.k, || {
                rig.triggers(e, self.k / 2.4)
            }) {
                return false;
            }
            self.last_pull = Some(pull);
        }
        let stamp = (e.down.map(|n| n.min(12)), e.release);
        if self.last_keys != stamp {
            if !texture(
                &self.keys,
                r(-108, -108, w + 216., h + 216.),
                self.k,
                || {
                    rig.bumpers(e);
                    rig.pressing(art, e, self.k / 2.4);
                },
            ) {
                return false;
            }
            self.last_keys = stamp;
        }
        true
    }
    fn pose(&self, e: &Echo, flight: Option<Rect>, focus: bool, display: &mut Display) {
        let rig = rig(e.device.kind());
        let p = e.device.pad;
        show(&self.focus, if focus { 1. } else { 0. });
        let glow = e.glow();
        show(&self.light, glow);
        let enter = ease(e.age as f64 / 10.);
        let bounce = if e.joined {
            1. - ease(e.joined_age as f64 / 14.)
        } else {
            0.
        };

        let b = self.base;
        let scale = flight.map_or_else(
            || (0.85 + 0.15 * enter) * (1. + 0.015 * glow + 0.03 * bounce),
            |target| target.width / self.shell.width,
        );

        let center = flight.unwrap_or(b);
        let (w, _) = rig.size;
        let k = self.shell.width / w;
        let axes = super::super::panels::stick_axes(&p).map(f64::from);
        for (i, stick) in self.sticks.iter().enumerate() {
            let (x, y) = rig.sticks[i];
            let (dx, dy) = (axes[i * 2], axes[i * 2 + 1]);
            let reach = dx.hypot(dy);
            let click = e.power([B::LEFT_CLICK, B::RIGHT_CLICK][i]);
            let gain = rig.radius * 0.45 / reach.max(0.70);
            let rad = (rig.radius + 5.) * (1. - 0.09 * click);
            let opacity = if reach < 0.01 && click == 0. { 0. } else { 1. };
            show(&stick.socket, opacity);
            show(&stick.cap, opacity);
            if opacity > 0. {
                place(
                    &stick.cap,
                    r(
                        self.shell.x + k * (x + dx * gain - rad),
                        self.shell.y + k * (y - dy * gain - rad),
                        k * 2. * rad,
                        k * 2. * rad,
                    ),
                );
            }
        }

        let mut put = |part: &Part| {
            let f = part.rect.get();
            let frame = r(
                center.mid_x() + scale * (f.x - b.mid_x()),
                center.mid_y() + scale * (f.y - b.mid_y()),
                scale * f.width,
                scale * f.height,
            );
            display.put(part, frame, enter);
        };
        for part in [
            &self.luminous,
            &self.light,
            &self.focus,
            &self.shade,
            &self.triggers,
            &self.body,
        ] {
            put(part);
        }
        for stick in &self.sticks {
            put(&stick.socket);
            put(&stick.cap);
        }
        put(&self.keys);
    }
}
#[derive(Clone, PartialEq)]
struct Layout {
    geometry: (f64, f64, f64),
    ids: [(Kind, bool, Option<String>); 4],
    real: usize,
    count: usize,
    teams: Option<&'static str>,
}
#[derive(Clone, PartialEq)]
struct DiagramState {
    game: usize,
    style: crate::PadStyle,
    buttons: u16,
    left: bool,
    right: bool,
}
#[derive(Clone)]
pub(in crate::ui) struct Hero {
    seat: usize,
    kind: Kind,
    size: (f64, f64, f64),

    card: Card,
    // Wires and pinheads must be above the controller. Only the top strip
    // follows analog trigger travel. The rest is stable between button edges.
    diagram: [Part; 2],
    labels: Option<DiagramState>,
    pull: Option<(u8, u8)>,
}
impl Hero {
    fn diagram(&mut self, room: &Room, scale: BoardScale, travel: f64) -> bool {
        let i = self.seat;
        let p = room.cards.devices[i].device.pad;
        let style = &room.plan.options.pads[i];
        let state = DiagramState {
            game: room.plan.game_id,
            style: style.clone(),
            buttons: p.buttons,
            left: p.left_x != 0 || p.left_y != 0,
            right: p.right_x != 0 || p.right_y != 0,
        };
        let pull = (p.left_trigger, p.right_trigger);
        let opacity = 4. * travel - 3.;
        let dirty = self.labels.as_ref() != Some(&state)
            || self
                .pull
                .is_none_or(|old| (old.0 > 0, old.1 > 0) != (pull.0 > 0, pull.1 > 0));
        for (part, area) in [r(24, 236, 1488, 192), r(24, 428, 1488, 304)]
            .into_iter()
            .enumerate()
        {
            let layer = &self.diagram[part];
            show(layer, opacity);
            if opacity <= 0. || !dirty && (part == 1 || self.pull == Some(pull)) {
                continue;
            }
            place(layer, scale.rect(area));
            if !texture(layer, area, scale.factor * self.size.2, || {
                settings::Diagram {
                    cards: &room.cards,
                    plan: &room.plan,
                    classic: style.classic_scope,
                }
                .diagram(i)
            }) {
                return false;
            }
        }
        if opacity > 0. {
            self.labels = Some(state);
            self.pull = Some(pull);
        }
        true
    }
}

#[derive(Default)]
pub(in crate::ui) struct Baker {
    layout: Option<Layout>,
    cards: Vec<Card>,
    hero: Option<Hero>,
}
#[derive(Clone)]
pub(in crate::ui) enum Pictures {
    Blank,
    Players(Vec<Card>),
    Live(Box<Hero>),
}
impl Pictures {
    pub(in crate::ui) fn active(&self) -> bool {
        !matches!(self, Self::Blank)
    }
    pub(in crate::ui) fn show(&self, room: &Room, display: &mut Display) {
        match self {
            Self::Blank => {}
            Self::Players(cards) => {
                let focus = room.current();
                for (i, card) in cards.iter().enumerate() {
                    card.pose(
                        &room.cards.devices[i],
                        None,
                        focus == Some(Zone::Seat(i)),
                        display,
                    );
                }
            }
            Self::Live(h) => {
                let i = h.seat;
                let e = &room.cards.devices[i];
                let t = room
                    .inspection
                    .as_ref()
                    .map_or(1., |s| ((room.now - s.opened) / 0.2).clamp(0., 1.));
                let from = room
                    .cards
                    .pad_area(i, if room.cards.count > 2 { 1. } else { 0. });
                let area = tween(from, settings::HERO, t * t * (3. - 2. * t));
                let shell = rig(e.device.kind()).bounds(area);
                let scale = BoardScale::new(h.size.0, h.size.1);
                h.card.pose(e, Some(scale.rect(shell)), false, display);
                for p in &h.diagram {
                    display.put(p, p.rect.get(), 1.);
                }
            }
        }
        display.finish();
    }
}
impl Baker {
    pub(in crate::ui) fn prepare(
        &mut self,
        art: &Artwork,
        room: &Room,
        size: (f64, f64, f64),
    ) -> Pictures {
        let pictures = self.bake(art, room, size);
        // Only the active layout can reuse these textures on the next
        // sample. A frame still on screen owns its own strong references.
        if !matches!(pictures, Pictures::Live(_)) {
            self.hero = None;
        }
        if !matches!(pictures, Pictures::Players(_)) {
            self.cards.clear();
            self.layout = None;
        }
        pictures
    }
    fn bake(&mut self, art: &Artwork, room: &Room, size: (f64, f64, f64)) -> Pictures {
        let (width, height, ratio) = size;
        let scale = BoardScale::new(width, height);
        let cards = &room.cards;
        if room.inspecting()
            && !room.away
            && room.seat < cards.count
            && let Some(inspect) = &room.inspection
            && !cards.devices[room.seat].device.is_half()
            && !cards.devices[room.seat].offline
        {
            let i = room.seat;
            let e = &cards.devices[i];
            if self
                .hero
                .as_ref()
                .is_none_or(|h| (h.seat, h.kind, h.size) != (i, e.device.kind(), size))
            {
                self.hero = Card::new(art, room, i, scale, ratio).map(|card| Hero {
                    seat: i,
                    kind: e.device.kind(),
                    size,
                    diagram: Default::default(),
                    card,
                    labels: None,
                    pull: None,
                });
            }
            if let Some(h) = &mut self.hero {
                let t = ((room.now - inspect.opened) / 0.2).clamp(0., 1.);
                if h.card.paint(art, e) && h.diagram(room, scale, t * t * (3. - 2. * t)) {
                    return Pictures::Live(Box::new(h.clone()));
                }
            }
            self.hero = None;
            return Pictures::Blank;
        }
        let real = cards
            .pending
            .iter()
            .position(Option::is_some)
            .unwrap_or(cards.count);
        let stable = room.page == ScreenPage::Lobby
            && !room.in_game
            && !room.away
            && room.hover.is_none()
            && cards.count > 0
            && !room.is_moving()
            && cards.devices[..cards.count]
                .iter()
                .all(|e| !e.offline && !e.device.is_half());

        if !stable {
            return Pictures::Blank;
        }
        let layout = Layout {
            geometry: (width, height, ratio),
            ids: std::array::from_fn(|i| {
                (
                    cards.devices[i].device.kind(),
                    cards.devices[i].joined,
                    room.names[i].clone(),
                )
            }),
            count: cards.count,
            real,
            teams: (room.plan.rule().team && cards.seats > 1)
                .then(|| room.plan.team_order(cards.seats)),
        };

        if self.layout.as_ref() != Some(&layout) {
            let Some(new) = (0..real)
                .map(|i| Card::new(art, room, i, scale, ratio))
                .collect::<Option<Vec<_>>>()
            else {
                return Pictures::Blank;
            };
            self.cards = new;
            self.layout = Some(layout);
        }
        if !self
            .cards
            .iter_mut()
            .zip(&cards.devices)
            .all(|(c, e)| c.paint(art, e))
        {
            self.layout = None;
            return Pictures::Blank;
        }
        Pictures::Players(self.cards.clone())
    }
}
#[derive(Default)]
pub(in crate::ui) struct Display {
    root: Option<Retained<CALayer>>,
    parts: Vec<Retained<CALayer>>,
    ratio: f64,
    cursor: usize,
}
impl Display {
    pub(in crate::ui) fn clear(&mut self) {
        if let Some(root) = self.root.take() {
            root.removeFromSuperlayer();
        }
        self.parts.clear();
        self.cursor = 0;
    }
    pub(in crate::ui) fn begin(&mut self, parent: &CALayer, size: (f64, f64, f64), flip: bool) {
        let (width, height, ratio) = size;
        self.ratio = ratio;
        let root = self.root.get_or_insert_with(|| {
            let root = CALayer::layer();
            parent.addSublayer(&root);
            root
        });
        root.setGeometryFlipped(flip);
        let frame = r(0, 0, width, height).ns();
        if root.frame() != frame {
            root.setFrame(frame);
        }
        self.cursor = 0;
    }
    fn put(&mut self, part: &Part, frame: Rect, alpha: f64) {
        let pixels = part.pixels.borrow();
        let Some(image) = pixels.as_ref() else {
            return;
        };
        if self.cursor >= self.parts.len() {
            let layer = CALayer::layer();
            if let Some(root) = &self.root {
                root.addSublayer(&layer);
            }
            self.parts.push(layer);
        }
        let layer = &self.parts[self.cursor];
        self.cursor += 1;
        if layer.contentsScale() != self.ratio {
            layer.setContentsScale(self.ratio);
        }
        if layer.isHidden() {
            layer.setHidden(false);
        }
        let crop = part.crop.get().unwrap_or(r(0, 0, 1, 1)).ns();
        if layer.contentsRect() != crop {
            layer.setContentsRect(crop);
        }
        if layer.frame() != frame.ns() {
            layer.setFrame(frame.ns());
        }
        let a = (alpha * part.alpha.get().unwrap_or(1.)) as f32;
        if layer.opacity() != a {
            layer.setOpacity(a);
        }
        assign(layer, image);
    }
    fn finish(&self) {
        for layer in &self.parts[self.cursor..] {
            if !layer.isHidden() {
                layer.setHidden(true);
                // SAFETY: nil releases only the private layer’s previous image.
                unsafe { layer.setContents(None) };
            }
        }
    }
}
/// Synchronous export into offscreen stills.
#[derive(Default)]
pub struct Layers {
    baker: Baker,
    display: Display,
}
impl Layers {
    pub fn clear(&mut self) {
        self.display.clear();
        self.baker = Baker::default();
    }
    pub fn compose(
        &mut self,
        parent: &CALayer,
        room: &Room,
        art: &mut Artwork,
        width: f64,
        height: f64,
        ratio: f64,
    ) -> bool {
        let layered = self.update(parent, room, art, width, height, ratio);
        std::mem::replace(&mut art.layered, layered) != layered
    }
    pub fn update(
        &mut self,
        parent: &CALayer,
        room: &Room,
        art: &Artwork,
        width: f64,
        height: f64,
        ratio: f64,
    ) -> bool {
        let pictures = self.baker.prepare(art, room, (width, height, ratio));
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.display
            .begin(parent, (width, height, ratio), !parent.isGeometryFlipped());
        pictures.show(room, &mut self.display);
        CATransaction::commit();
        pictures.active()
    }
}
