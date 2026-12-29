//! A match from the menu's side: the wait for the last one, what came back from it, and one that did not start.
use super::*;

impl Desk {
    /// macOS asks something while a match opens, or that is over. The match goes on when somebody has answered.
    pub fn question_over_loading(&mut self, on: bool) {
        let room = self.front.room_mut();
        let words = match on {
            true => "Your Mac is asking a question. Answer it with the mouse or keyboard.",
            false => "Loading…",
        };
        if room.in_game && !self.waiting && !room.stopping && room.busy_text != words {
            room.busy_text = words.into();
            self.changed = true;
        }
    }
    /// The match that was asked for has to wait: the engine of the last one still finishes behind the menu.
    pub fn wait_for_last(&mut self) {
        let room = self.front.room_mut();
        (room.in_game, room.show_menu) = (true, false);
        room.busy_text =
            "The last match is still finishing. This one starts right after it.".into();
        (self.waiting, self.changed) = (true, true);
    }
    /// The wait is over: the match starts now, or nobody wants it any more. The menu is as it was before.
    pub fn stop_waiting(&mut self) {
        if !std::mem::take(&mut self.waiting) {
            return;
        }
        let now = self.now;
        let room = self.front.room_mut();
        room.in_game = false;
        room.busy_text.clear();
        room.open(ScreenPage::Lobby);
        room.focus = Zone::Play;
        room.party.handoff(now);
        self.carry_out();
    }
    /// The wait is over, and the match that waited may start: [`Self::last_match_ended`] was before this. "Continue" was
    /// pressed before the last match wrote its last checkpoint. It goes on from what is offered now, with the difficulty
    /// and the skulls of that one. `None`: there is nothing to go on with any more, and the page says so.
    pub fn after_waiting(&mut self, request: LaunchRequest) -> Option<LaunchRequest> {
        if request.resume.is_none() {
            return Some(request);
        }
        let mission = |p: &&Progress| p.game == request.game && Some(p.map) == request.map;
        let saved = self.front.room().progress.iter().find(mission).cloned();
        let on = saved
            .ok_or_else(|| "That saved game is gone.".to_owned())
            .and_then(|saved| request.going_on(&saved, &self.places));
        match on {
            Ok(request) => Some(request),
            Err(words) => {
                self.stop_waiting();
                self.front.room_mut().flash(words, 8.);
                self.carry_out();
                None
            }
        }
    }
    /// The engine of a match that the players had left ([`Self::returned`]) has ended too. What it saved last is there
    /// now. The players may be anywhere in the menu, so nothing else moves. `trouble`: it did not end well.
    pub fn last_match_ended(&mut self, trouble: Option<&str>, now: f64) {
        self.now = now;
        let (films, creations) = (self.places.films(ENGINES), self.places.creations());
        let progress = self.places.progress();
        let room = self.front.room_mut();
        room.now = now;
        let film = |room: &Room, zone| match zone {
            Zone::Film(i) => room.films.get(i).cloned(),
            _ => None,
        };
        // A new film is the first in its list, and moves the others.
        let films_page = room.page == ScreenPage::Films;
        let chosen = room
            .current()
            .filter(|_| films_page)
            .and_then(|z| film(room, z));
        let layouts = room.page == ScreenPage::Chooser(MatchField::Layout);
        let layout = room.plan.layouts.get(room.cursor).filter(|_| layouts);
        let layout = layout.map(|l| l.file.clone());
        (room.films, room.progress) = (films, progress);
        room.plan.reload_creations(creations, None);
        if let Some(chosen) = chosen {
            let mut there = room.actions().into_iter();
            let at = there.position(|zone| film(room, zone).as_ref() == Some(&chosen));
            room.cursor = at.unwrap_or(0);
        }
        if let Some(file) = layout {
            let at = room.plan.layouts.iter().position(|l| l.file == file);
            room.cursor = at.unwrap_or(0);
        }
        if let Some(words) = trouble {
            room.flash(words, 10.);
        }
        self.changed = true;
        self.carry_out();
    }

    /// The match that [`Outcome::Launch`] asked for is over, or its players have left it. Gives who held which controller at its end, in player
    /// order: the lobby has to give each player their own again.
    pub fn returned(&mut self, exit_code: i32, now: f64) -> Vec<Holder> {
        self.now = now;
        let left = self.places.take_left().unwrap_or_default();
        let (films, creations) = (self.places.films(ENGINES), self.places.creations());
        let progress = self.places.progress();
        // What the players changed in the match is in the file by now. Ours is older, and would undo it.
        let (memory, _) = self.places.recall();
        let room = self.front.room_mut();
        room.now = now;
        (room.films, room.progress) = (films, progress);
        (room.in_game, room.show_menu, room.stopping) = (false, false, false);
        room.busy_text.clear();
        if memory.selection.is_some() {
            let o = &mut room.plan.options;
            (o.pads, o.volume) = (memory.options.pads, memory.options.volume);
            o.normalize();
            self.since.takes(o);
        }
        room.plan.reload_creations(creations, None);
        room.open(ScreenPage::Lobby);
        room.focus = Zone::Play;
        room.played = exit_code == 0;
        room.party.handoff(now);
        if let Some(words) = stop_words(exit_code) {
            room.flash(words, 8.);
        } else if left.completed && room.plan.next_mission() {
            room.played = false;
            let words = format!("Mission complete. Next: {}.", next_name(room));
            room.flash(words, 8.);
            keep(room, &self.places, self.set_up, &mut self.since);
        }
        if room.chosen_checkpoint().is_some() {
            room.focus = Zone::Continue;
        }
        self.name_seats(&left);
        self.carry_out();
        left.seats
    }
    /// Somebody may have gone on with another controller during the match.
    fn name_seats(&mut self, left: &Ended) {
        let seats = &mut self.front.room_mut().party.seats;
        for (seat, holder) in seats.iter_mut().zip(&left.seats) {
            let d = &mut seat.device;
            if d.name != holder.name || holder.kind.is_some() {
                d.kind = holder.kind;
            }
            d.name.clone_from(&holder.name);
            (d.twin, d.ids) = (holder.twin, holder.ids.clone());
        }
    }
    /// The same match once more, as the players left it: with their controllers, and with what they changed in its menu.
    pub fn again(&mut self, request: &LaunchRequest) -> LaunchRequest {
        let left = self.places.take_left().unwrap_or_default();
        let (memory, _) = self.places.recall();
        let mut request = request.clone();
        // From the beginning, also when it had gone on from a checkpoint.
        request.resume = None;
        if memory.selection.is_some() {
            let mut o = memory.options;
            o.normalize();
            request.volume = (o.volume > 0).then_some(o.volume as u8);
            for (player, style) in request.players.iter_mut().zip(o.pads) {
                player.style = style;
            }
        }
        for (player, holder) in request.players.iter_mut().zip(&left.seats) {
            if player.name != holder.name || holder.kind.is_some() {
                player.kind = holder.kind;
            }
            player.name.clone_from(&holder.name);
            (player.twin, player.ids) = (holder.twin, holder.ids.clone());
        }
        self.name_seats(&left);
        request
    }
    /// The name of the device that is heard now.
    pub fn hear(&mut self, sound: String) {
        let room = self.front.room_mut();
        if room.sound != sound {
            room.sound = sound;
            self.changed = true;
        }
    }
    /// The screen is another one than when this request was made.
    pub fn fit(&self, request: &mut LaunchRequest) {
        let options = &self.front.room().plan.options;
        request.picture = crate::launch::picture(options, self.screen);
    }
    /// One more sentence about the match that [`Self::returned`] has just told of.
    pub fn also(&mut self, words: &str) {
        let room = self.front.room_mut();
        let first = if room.now < room.notice_until {
            format!("{} ", room.notice)
        } else {
            String::new()
        };
        room.flash(first + words, 12.);
        self.carry_out();
    }
    /// The match did not even start. Gives what [`Self::returned`] gives.
    pub fn not_started(&mut self, words: &str, now: f64) -> Vec<Holder> {
        let seats = self.returned(0, now);
        let room = self.front.room_mut();
        room.played = false;
        room.flash(format!("The match could not start. {words}"), 10.);
        self.carry_out();
        seats
    }
    /// The game itself does not play this choice, although the lobby offered it. Gives what [`Self::returned`] gives.
    pub fn refused(&mut self, now: f64) -> Vec<Holder> {
        let seats = self.returned(0, now);
        let room = self.front.room_mut();
        room.played = false;
        if room.film {
            // Its map and rules are its own, not what is chosen here.
            room.flash("Halo can’t play this film. Choose another one.", 10.);
            self.carry_out();
            return seats;
        }
        let plan = &room.plan;
        let (rule, map) = (&plan.rule().name, &plan.level().name);
        let layout = &plan.layout().name;
        let own_layout = !plan.layout().file.is_empty();
        let words = if plan.layouts.len() > 1 {
            let original = own_layout && plan.layouts.iter().any(|l| l.file.is_empty());
            let other = if original {
                "Original"
            } else {
                "another layout"
            };
            format!(
                "{rule} can’t be played with the “{layout}” layout. Choose {other} or another map."
            )
        } else if plan.maps.len() > 1 {
            format!("{rule} can’t be played on {map}. Choose another map.")
        } else {
            format!("{rule} can’t be played on {map}. Choose another variant.")
        };
        room.flash(words, 10.);
        self.carry_out();
        seats
    }
}
