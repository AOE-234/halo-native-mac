//! Connecting a controller: hn-input's guide as a page of the menu. The app hands in what hn-input knows
//! ([`Room::controllers`]) and carries out what the guide asks for ([`Command::Controllers`]).
use crate::{Command, Room, ScreenPage};
use hn_input::{
    DeviceStatus,
    pairing::{Bluetooth, Event, Method, Pairing, Stage},
};
use std::time::Duration;

/// What the page needs to know.
#[derive(Clone, Debug, Default)]
pub struct Connecting {
    pub guide: Pairing,
    pub there: Vec<DeviceStatus>,
    pub bluetooth: Bluetooth,
}

impl Room {
    fn guide_clock(&self) -> Duration {
        Duration::from_secs_f64(self.now.max(0.))
    }
    /// Every controller there is, and the Mac's Bluetooth. Call it every tick, after [`Party::update`](crate::Party).
    /// True when the page has to be painted again.
    pub fn controllers(&mut self, there: Vec<DeviceStatus>, bluetooth: Bluetooth) -> bool {
        let now = self.guide_clock();
        let c = &mut self.connecting;
        let before = (c.guide.stage().clone(), c.bluetooth);
        (c.there, c.bluetooth) = (there, bluetooth);
        let effects = c.guide.update(now, &c.there);
        self.commands
            .extend(effects.into_iter().map(Command::Controllers));
        let c = &self.connecting;
        matches!(self.page, ScreenPage::Connect | ScreenPage::Setup)
            && before != (c.guide.stage().clone(), c.bluetooth)
    }
    pub(crate) fn guide_event(&mut self, event: Event) {
        let now = self.guide_clock();
        let c = &mut self.connecting;
        let effects = c.guide.event(event, now, &c.there);
        self.commands
            .extend(effects.into_iter().map(Command::Controllers));
        self.commands.push(Command::Refresh);
    }
    /// The kind of controller whose steps are on the page.
    pub(crate) fn guide_method(&self) -> Option<Method> {
        match self.connecting.guide.stage() {
            Stage::Connect { method, .. } => Some(*method),
            _ => None,
        }
    }
}
