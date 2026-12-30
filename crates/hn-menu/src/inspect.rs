//! A controller test owns input until the controller that opened it leaves.
//! Durations use the clock of the last report. A slow frame cannot postpone a hold.
use crate::{Command, Control, HOLD, InputAction, PadLabels, Room, ScreenPage, Zone};

#[derive(Debug, Clone)]
pub(crate) struct Inspection {
    pub opened: f64,
    pub exit: Option<f64>,
    pub menu: Option<f64>,
}
impl Room {
    pub fn inspecting(&self) -> bool {
        self.inspection.is_some() && self.page == ScreenPage::Controls
    }
    pub fn testing(&self) -> bool {
        self.inspecting()
    }
    pub(crate) fn inspect(&mut self, seat: usize) {
        if self.in_game {
            return;
        }
        if !self.party.seats.get(seat).is_some_and(|s| s.online) {
            if self.party.seats.is_empty() {
                self.act(Zone::Connect)
            } else {
                self.seat = seat.min(3);
                self.inspection = None;
                self.open(ScreenPage::Controls);
            }
            return;
        }
        self.seat = seat;
        self.open(ScreenPage::Controls);
        self.inspection = Some(Inspection {
            opened: self.now,
            exit: None,
            menu: None,
        });
    }
    pub(crate) fn inspection_moving(&self) -> bool {
        self.inspecting()
            && self
                .inspection
                .as_ref()
                .is_some_and(|s| self.now - s.opened < 0.22 || s.exit.is_some() || s.menu.is_some())
    }
    pub(crate) fn show_inspection_settings(&mut self) {
        if self.inspecting() {
            self.inspection = None;
            self.open(ScreenPage::Controls);
        }
    }
    pub(crate) fn inspection_consumes(&self, action: InputAction, who: Option<usize>) -> bool {
        if self.page != ScreenPage::Controls || self.inspection.is_none() {
            return false;
        }
        if who.is_some_and(|i| i != self.seat) {
            return true;
        }
        // Escape leaves immediately. A physical cancel button can still be tested.
        !matches!(action, InputAction::Back(i) if self.party.seats.get(i).is_some_and(|s| s.device.pad.buttons & s.device.cancel() == 0))
    }
    pub(crate) fn tick_inspection(&mut self) {
        if self.page != ScreenPage::Controls {
            return;
        }
        let Some(i) = &mut self.inspection else {
            return;
        };
        let Some(s) = self.party.seats.get(self.seat).filter(|s| s.online) else {
            self.back();
            return;
        };
        let down = s.device.pad.buttons;
        let now = self.now;
        let held = |since: &mut Option<f64>, active: bool| {
            if active {
                now - *since.get_or_insert(now) >= HOLD
            } else {
                *since = None;
                false
            }
        };
        let last = (i.exit, i.menu);
        if held(&mut i.exit, down & s.device.cancel() != 0) {
            self.back();
        } else if held(&mut i.menu, down & Control::START != 0) {
            self.show_inspection_settings()
        } else if last != (i.exit, i.menu) {
            self.commands.push(Command::Refresh);
        }
    }
    /// Translate a seat's short confirmation pulse to the current controller.
    pub fn motor_pulses(&self) -> [bool; 4] {
        let mut on = [false; 4];
        if !self.away && (!self.in_game || self.show_menu && self.page == ScreenPage::Controls) {
            for (i, seat) in self.party.seats.iter().enumerate() {
                if seat.online
                    && self.vibration[i] > self.now
                    && self.plan.options.pads[i].vibration
                    && let Some(motor) = on.get_mut(seat.device.place)
                {
                    *motor = true
                }
            }
        }
        on
    }
    pub(crate) fn vibrate(&mut self, i: usize) {
        if self.plan.options.pads.get(i).is_some_and(|p| p.vibration)
            && self.party.seats.get(i).is_some_and(|s| s.online)
        {
            self.vibration[i] = self.now + 0.12;
        }
    }
}
