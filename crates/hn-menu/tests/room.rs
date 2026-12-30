//! Halo Couch's own lobby tests, with controllers as hn-input reports them.
mod common;
use common::{SCREEN, Scratch, mode, plan};
use hn_abi::services::PadState;
use hn_menu::{
    Charge, Command, Control as C, Device, Film, HOLD, InputAction as A, Kind, MatchField,
    Objective, Options, PadLabels, PadStyle, Party, Progress, Room, ScreenPage as P, Seat, Setting,
    Shelf, Zone as Z,
};
use std::fs;

fn device(n: usize) -> Device {
    Device {
        place: n,
        name: format!("Xbox Pad {n}"),
        ..Default::default()
    }
}
fn room() -> Room {
    Room::new(plan())
}
/// A room with this many players, some time after they joined.
fn room_of(n: usize) -> (Room, Vec<Device>) {
    let mut r = room();
    let (party, pads) = joined(n);
    r.party = party;
    r.now = 2.;
    r.sync_party_size();
    r.commands.clear();
    (r, pads)
}
/// One look at the controllers, as the app does it.
fn look(r: &mut Room, pads: &[Device], now: f64) {
    r.now = now;
    let actions = r
        .party
        .update(pads, now, r.in_game, r.show_menu, !r.stopping);
    r.accept(actions);
    r.tick();
}
fn take(r: &mut Room) -> Vec<Command> {
    let mut all = std::mem::take(&mut r.commands);
    all.retain(|c| *c != Command::Refresh);
    all
}
fn row(setting: Setting) -> usize {
    Setting::ALL.iter().position(|s| *s == setting).unwrap()
}
/// Puts the cursor on this.
fn go(r: &mut Room, zone: Z) {
    r.cursor = r.actions().iter().position(|z| *z == zone).unwrap();
}
/// The menu of a match with this many players, open and ready for a press.
fn menu_of(n: usize) -> (Room, Vec<Device>) {
    let (mut r, mut pads) = room_of(n);
    r.in_game = true;
    look(&mut r, &pads, 3.);
    pads[0].pad.buttons = C::START;
    look(&mut r, &pads, 3.1);
    pads[0].pad.buttons = 0;
    look(&mut r, &pads, 3.2);
    assert!(r.show_menu && r.page == P::Match);
    // For the first second it listens only to the player who opened it.
    look(&mut r, &pads, 4.5);
    r.commands.clear();
    (r, pads)
}
fn stick(v: f32) -> i16 {
    (v * 32767.).round() as i16
}
fn trigger(v: f32) -> u8 {
    (v * 255.).round() as u8
}
/// Stick and trigger travel as Halo Couch's tests write it: left x and y, right x and y, left and right trigger.
fn axes(pad: &mut PadState, a: [f32; 6]) {
    pad.left_x = stick(a[0]);
    pad.left_y = stick(a[1]);
    pad.right_x = stick(a[2]);
    pad.right_y = stick(a[3]);
    pad.left_trigger = trigger(a[4]);
    pad.right_trigger = trigger(a[5]);
}
fn joined(n: usize) -> (Party, Vec<Device>) {
    let mut party = Party::new();
    let mut pads = (0..n).map(device).collect::<Vec<_>>();
    assert!(party.update(&pads, 0., false, false, true).is_empty());
    for (i, p) in pads.iter_mut().enumerate() {
        p.pad.buttons = [C::SOUTH, C::EAST, C::WEST, C::NORTH][i % 4]
    }
    assert_eq!(
        party.update(&pads, 0.05, false, false, true),
        (0..n.min(4)).map(A::Join).collect::<Vec<_>>()
    );
    for p in &mut pads {
        p.pad.buttons = 0
    }
    assert!(party.update(&pads, 0.06, false, false, true).is_empty());
    (party, pads)
}

#[test]
fn every_button_but_start_reaches_the_game_and_a_tap_lasts_a_step() {
    let mut s = Seat::new(device(0));
    let style = PadStyle {
        classic_scope: true,
        ..Default::default()
    };
    assert_eq!(
        C::GAMEPLAY.iter().fold(0, |all, b| all | b),
        0xf3ff & !C::START
    );
    for (i, button) in C::GAMEPLAY.into_iter().enumerate() {
        let t = 2. + i as f64;
        s.device.pad.buttons = button;
        assert_eq!(s.route(&style, t).buttons, button);
        s.device.pad.buttons = 0;
        assert_eq!(s.route(&style, t + 0.004).buttons, button);
        assert_eq!(s.route(&style, t + 0.025), PadState::default());
    }
    s.device.pad.buttons = C::SOUTH;
    s.route(&style, 50.);
    s.route(&style, 50.155);
    s.device.pad.buttons = 0;
    assert_eq!(s.route(&style, 50.156).buttons, 0);
    for ours in [C::START, C::EXIT] {
        s.device.pad.buttons = ours;
        assert_eq!(s.route(&style, 50.4).buttons, 0);
    }
}

#[test]
fn seat_routing_is_independent_and_fast_taps_never_cross_a_menu() {
    let (mut party, mut pads) = joined(4);
    let mut settings = vec![PadStyle::default(); 4];
    let mut out = [PadState::default(); 4];
    assert_eq!(party.route(&mut out, &settings, 1., false), 15);
    for i in 0..4 {
        pads[i].pad.right_x = 21954;
        let t = 2. + i as f64;
        party.update(&pads, t, true, false, true);
        party.route(&mut out, &settings, t, false);
        for (index, p) in out.iter().enumerate() {
            assert_eq!(p.right_x > 21000, index == i);
            assert_eq!(*p != PadState::default(), index == i);
        }
        pads[i].pad = PadState::default();
    }
    settings[0].sensitivity = 150;
    settings[1].invert = true;
    settings[2].swap_sticks = true;
    settings[3].swap_shoulders = true;
    for pad in &mut pads {
        axes(&mut pad.pad, [0.9, -0.12, 0.5, 0.8, 0.95, 1.])
    }
    party.update(&pads, 6., true, false, true);
    party.route(&mut out, &settings, 6., false);
    // Half a push is 16384 in whole numbers, and this player asked for half as much again.
    assert_eq!(out[0].right_x, 24576);
    assert!(out[1].right_y < -26000);
    assert_eq!(out[2].right_x, out[1].left_x);
    assert_eq!(out[2].left_x, out[1].right_x);
    assert_eq!(out[3].buttons, 0x300);
    assert_eq!(out[3].left_trigger, 0);
    assert_eq!(out[1].right_trigger, 255);
    assert_eq!(party.route(&mut out, &settings, 6.02, true), 0);
    assert_eq!(out, [PadState::default(); 4]);
    party.handoff(6.03);
    // The scope was in, and the zoom button may be pressed until it is out again. Nothing else.
    for k in 0..20 {
        party.route(&mut out, &settings, 6.5 + f64::from(k) * 0.05, false);
        let rest = |p: &PadState| p.buttons & !C::RIGHT_CLICK == 0;
        assert!(out.iter().all(rest));
        assert!(
            out.iter()
                .all(|p| p.left_trigger == 0 && p.right_trigger == 0)
        );
    }
    assert!(
        out.iter()
            .all(|p| p.left_trigger == 0 && p.right_trigger == 0 && p.buttons == 0)
    );
}

#[test]
fn dead_zones_saturate_and_the_far_end_of_an_axis_is_fine() {
    let mut s = Seat::new(device(0));
    let style = PadStyle {
        dead_zone: 20,
        sensitivity: 200,
        ..Default::default()
    };
    s.route(&style, 0.);
    axes(&mut s.device.pad, [0.19, 0., 0.99, -0.75, 0., 1.]);
    let p = s.route(&style, 0.1);
    assert_eq!(
        (
            p.left_x,
            p.left_y,
            p.right_x,
            p.right_y,
            p.left_trigger,
            p.right_trigger
        ),
        (0, 0, 32767, -32767, 0, 255)
    );
    s.device.pad = PadState {
        left_x: i16::MIN,
        right_y: i16::MIN,
        ..Default::default()
    };
    let style = PadStyle {
        invert: true,
        ..Default::default()
    };
    let p = s.route(&style, 1.);
    assert_eq!((p.left_x, p.right_y), (-32767, 32767));
    // With nothing changed, every value passes as it is.
    for v in -32767..=32767 {
        s.device.pad.right_x = v;
        s.device.pad.right_y = 0;
        assert_eq!(s.route(&PadStyle::default(), 2.).right_x, v);
    }
}

#[test]
fn a_dead_zone_keeps_the_direction_of_a_diagonal_push() {
    let mut s = Seat::new(device(0));
    let style = PadStyle {
        dead_zone: 20,
        ..Default::default()
    };
    // Mostly sideways with a little up. The small half stays in proportion.
    axes(&mut s.device.pad, [0., 0., 0.6, 0.15, 0., 0.]);
    let p = s.route(&style, 0.);
    assert!(p.right_y > 0);
    assert!((f32::from(p.right_x) / f32::from(p.right_y) - 4.).abs() < 0.01);
    // A resting stick stays at rest, and movement grows from zero at the edge.
    axes(&mut s.device.pad, [0.14, 0.14, 0.201, 0., 0., 0.]);
    let p = s.route(&style, 0.1);
    assert_eq!((p.left_x, p.left_y, p.right_y), (0, 0, 0));
    assert!((1..100).contains(&p.right_x));
    // With no dead zone nothing changes.
    axes(&mut s.device.pad, [-0.5, 1., 0.01, -1., 0., 0.]);
    let p = s.route(&PadStyle::default(), 0.2);
    assert_eq!(
        (p.left_x, p.left_y, p.right_x, p.right_y),
        (-16384, 32767, 328, -32767)
    );
}

#[test]
fn triggers_wait_for_their_own_release_and_do_not_flicker_as_bumpers() {
    let mut s = Seat::new(device(0));
    let mut style = PadStyle {
        classic_scope: true,
        ..Default::default()
    };
    s.device.pad.left_trigger = trigger(0.9);
    s.device.pad.right_trigger = trigger(0.);
    s.handoff();
    s.route(&style, 0.);
    s.device.pad.right_trigger = trigger(1.);
    let p = s.route(&style, 0.1);
    assert_eq!((p.left_trigger, p.right_trigger), (0, 255));
    axes(&mut s.device.pad, [0.; 6]);
    s.route(&style, 0.2);
    style.swap_shoulders = true;
    for (t, value, down) in [
        (1., 0.26, false),
        (2., 0.3, true),
        (3., 0.26, true),
        (4., 0.15, false),
    ] {
        s.device.pad.left_trigger = trigger(value);
        assert_eq!(s.route(&style, t).buttons & 0x100 != 0, down, "{value}");
    }
}

#[test]
fn join_limit_disconnect_recovery_and_spare() {
    let (mut p, mut pads) = joined(5);
    assert!(!p.settled(0.949));
    assert!(p.settled(0.96));
    assert_eq!(p.seats.len(), 4);
    let absent = pads.remove(1);
    assert_eq!(p.update(&pads, 1., true, false, true), [A::Lost(1)]);
    assert_eq!(p.connected(), 3);
    assert_eq!(p.missing(), Some(1));
    let mut out = [PadState::default(); 4];
    assert_eq!(
        p.route(&mut out, &vec![PadStyle::default(); 4], 1., false),
        13
    );
    assert!(p.update(&pads, 1.1, true, false, true).is_empty());
    pads.push(absent.clone());
    assert_eq!(p.update(&pads, 1.15, true, false, true), [A::Recover(1)]);
    pads.pop();
    assert_eq!(p.update(&pads, 1.2, true, false, true), [A::Lost(1)]);
    pads.last_mut().unwrap().pad.buttons = C::WEST;
    assert_eq!(p.update(&pads, 1.4, true, true, true), [A::Recover(1)]);
    assert_eq!(
        p.seats.iter().map(|s| s.device.place).collect::<Vec<_>>(),
        [0, 4, 2, 3]
    );
    assert!(p.ready());
    pads.push(absent);
    assert!(p.update(&pads, 2.5, true, false, true).is_empty());
    assert_eq!(p.seats[1].device.place, 4);
}

#[test]
fn start_on_release_exit_chord_and_navigation_repeat() {
    let (mut p, mut pads) = joined(2);
    let mut send = |bits, t| {
        pads[0].pad.buttons = bits;
        p.update(&pads, t, true, false, true)
    };
    assert!(send(C::START, 1.).is_empty());
    assert_eq!(send(0, 1.03), [A::Menu(0)]);
    assert!(send(C::START, 2.).is_empty());
    assert!(send(C::EXIT, 2.03).is_empty());
    assert!(send(C::EXIT, 4.02).is_empty());
    assert_eq!(send(C::EXIT, 4.05), [A::End]);
    assert!(send(C::EXIT, 4.1).is_empty());
    assert!(send(C::START, 4.2).is_empty());
    assert!(send(0, 4.3).is_empty());
    pads[0].pad.left_y = stick(-0.75);
    assert_eq!(p.update(&pads, 5., false, false, true), [A::Move(0, 1)]);
    assert!(p.update(&pads, 5.25, false, false, true).is_empty());
    assert_eq!(p.update(&pads, 5.37, false, false, true), [A::Move(0, 1)]);
    assert!(p.update(&pads, 5.46, false, false, true).is_empty());
    assert_eq!(p.update(&pads, 5.51, false, false, true), [A::Move(0, 1)]);
    p.handoff(5.53);
    assert!(p.update(&pads, 6., true, true, true).is_empty());
    pads[0].pad.left_y = stick(0.);
    assert!(p.update(&pads, 6.1, true, true, true).is_empty());
    pads[0].pad.left_y = stick(0.58);
    assert_eq!(p.update(&pads, 6.2, true, true, true), [A::Move(0, -1)]);
}
#[test]
fn the_words_match_what_is_printed_on_the_controller() {
    let mut d = device(0);
    d.name = "DualSense Wireless Controller".into();
    assert_eq!(
        (d.confirm_name(), d.cancel_name(), d.view_name()),
        ("×", "○", "Create")
    );
    assert_eq!(d.short_name(), "DualSense");
    d.name = "Nintendo Switch Pro Controller".into();
    assert_eq!(d.short_name(), "Switch Pro");
    assert_eq!((d.confirm(), d.cancel()), (C::EAST, C::SOUTH));
    d.name = "Some USB Gamepad".into();
    assert_eq!(d.confirm(), C::SOUTH);
}

#[test]
fn navigation_setup_reconnect_and_saved_settings() {
    let mut room = room();
    // Nobody has joined: Play says how, where Halo Couch turned to its guide.
    room.act(Z::Play);
    assert!(room.page == P::Lobby && room.notice.contains("to join."));
    room.party = joined(4).0;
    // Somebody joined this moment. The press is not lost: the match starts as soon as they all have.
    room.now = 0.3;
    room.activate_current();
    room.tick();
    assert!(room.is_starting() && !room.commands.contains(&Command::Launch));
    room.now = 1.2;
    room.tick();
    assert!(!room.is_starting() && room.commands.contains(&Command::Launch));
    room.accept([A::Move(1, 0), A::Select(0)]);
    assert_eq!((room.current(), room.page), (Some(Z::More), P::Lobby));
    room.accept([A::Move(-1, 0)]);
    assert_eq!(room.current(), Some(Z::Play));
    room.accept([A::Move(0, -1)]);
    assert_eq!(room.current(), Some(Z::Field(MatchField::Map)));
    room.accept([A::Move(0, -1)]);
    assert_eq!(room.current(), Some(Z::Field(MatchField::Mode)));
    room.accept([A::Move(0, -1)]);
    assert_eq!(room.current(), Some(Z::Game(room.plan.game_id)));
    room.accept([A::Move(0, 1)]);
    assert_eq!(room.current(), Some(Z::Field(MatchField::Mode)));
    room.activate_current();
    assert_eq!(room.page, P::Chooser(MatchField::Mode));
    room.back();
    room.act(Z::Settings);
    let (rate, restore) = (row(Setting::FrameRate), row(Setting::Restore));
    room.adjust(rate, 1, false);
    assert_eq!(room.plan.options.fps, Some(60));
    room.adjust(rate, 1, false);
    assert_eq!(room.plan.options.fps, Some(120));
    room.plan.options.pads[1].invert = true;
    room.adjust(restore, 1, false);
    assert_eq!(room.plan.options.fps, Some(120));
    room.adjust(restore, 1, true);
    assert_eq!(room.plan.options.fps, None);
    assert!(room.plan.options.pads[1].invert);
    room.back();
    room.act(Z::Controls);
    room.seat = 3;
    room.act(Z::Row(7));
    assert!(room.commands.contains(&Command::Erase(3)));
    assert_eq!(room.page, P::Lobby);
    room.in_game = true;
    room.show_menu = false;
    room.accept([A::Lost(2)]);
    assert!(room.show_menu);
    assert_eq!(
        (room.seat, room.page, room.current()),
        (2, P::Match, Some(Z::Resume))
    );
    go(&mut room, Z::Controls);
    room.activate_current();
    assert_eq!(room.page, P::Controls);
    // The menu has been open for a while.
    room.now += 2.;
    room.accept([A::Shoulder(1)]);
    assert_eq!(room.seat, 3);
    room.back();
    assert_eq!(room.page, P::Match);
    room.commands.clear();
    room.act(Z::Films);
    room.act(Z::Film(0));
    room.act(Z::Remove(1));
    assert!(room.commands.iter().all(|c| *c == Command::Refresh));
}

#[test]
fn all_starters_and_legacy_coop_guidance() {
    let scratch = Scratch::new("starters");
    let places = scratch.places();
    let mut room = room();
    let data = room.plan.data.clone();
    let mut count = 0;
    for (i, g) in data.games.iter().enumerate() {
        room.plan.change_title(i);
        for (j, m) in g.modes.iter().enumerate() {
            room.plan.change_mode(j);
            assert_ne!(
                room.plan.objective(),
                "Follow the markers on your part of the screen.",
                "{} {}",
                g.id,
                m.id
            );
            for players in 2..=4 {
                room.party = joined(players).0;
                assert_eq!(
                    room.waiting_for_spawn(),
                    m.id == "campaign" && players > 2 && matches!(g.id.as_str(), "halo1" | "halo2")
                );
                let tip = room.mission_tip();
                let movie = m.id == "campaign"
                    && matches!(
                        (g.id.as_str(), room.plan.level().id),
                        ("halo1", 0) | ("halo2", 31) | ("halo4", 104)
                    );
                assert_eq!(tip.is_some(), room.waiting_for_spawn() || movie);
                if movie {
                    assert!(tip.unwrap().contains("movie"));
                    if g.id == "halo2" {
                        assert!(tip.unwrap().contains("bottom button"));
                    }
                }
                let request = room.request(&places, SCREEN).unwrap();
                assert_eq!((request.players.len(), request.picture.hz), (players, 120));
                assert_eq!(request.kind == Kind::Forge, m.id == "forge");
                room.in_game = true;
                room.show_menu = true;
                room.open(P::Match);
                assert_eq!(room.actions().contains(&Z::SaveMap), m.id == "forge");
                assert_eq!(room.actions().last(), Some(&Z::Finish));
            }
            count += 1;
        }
    }
    assert_eq!(count, 82);
}

#[test]
fn fourth_join_during_chooser_updates_the_rule_and_cursor() {
    let mut r = room();
    common::title(&mut r.plan, "halo2");
    common::mode(&mut r.plan, "juggernaut");
    r.open(P::Chooser(MatchField::Rule));
    r.cursor = 4;
    let (party, _) = joined(4);
    r.party = party;
    r.accept([A::Join(3)]);
    assert_eq!(r.plan.rule().name, "3 on 1");
    assert_eq!(r.cursor, 0);
    assert_eq!(r.actions().len(), 4);
    r.party.remove(2, 0.6);
    r.accept([A::Leave(2)]);
    assert_eq!(r.actions().len(), 5);
    assert_eq!(r.cursor, r.plan.rule_id);
    r.act(Z::Choice(0));
    assert_eq!(r.plan.rule().name, "2 on 1");
    r.party = joined(4).0;
    r.now = 3.;
    r.request_play();
    assert_eq!(r.plan.rule().name, "3 on 1");
    assert!(r.commands.iter().any(|c| matches!(c, Command::Launch)));
}

#[test]
fn the_players_column_and_all_computer_enemies_are_reachable_without_a_mouse() {
    let mut r = room();
    let (party, mut pads) = joined(1);
    r.party = party;
    r.now = 2.;
    r.sync_party_size();
    // Alone in a versus mode. Halo Couch sent this player to the computer enemies; now they are the button beside Play,
    // which goes to look around the map alone.
    assert!(r.offers_opponents());
    assert_eq!(r.rows()[1][..2], [Z::Play, Z::Opponents]);
    r.accept([A::Move(0, 1)]);
    assert_eq!(r.current(), Some(Z::Seat(0)));
    r.accept([A::Select(0)]);
    assert_eq!(r.page, P::Controls);
    assert_eq!(r.scope_tip(), "Scope: LT · Grenade: RS");
    r.act(Z::Row(2));
    assert!(r.plan.options.pads[0].classic_scope);
    assert!(r.plan.options.pads.iter().skip(1).all(|s| !s.classic_scope));
    assert_eq!(r.scope_tip(), "Scope: RS · Grenade: LT");
    r.act(Z::Row(2));
    r.accept([A::Back(0)]);
    assert_eq!(r.current(), Some(Z::Seat(0)));
    r.accept([A::Back(0)]);
    assert_eq!(r.current(), Some(Z::Play));
    pads[0].pad.right_x = stick(0.96);
    let shortcut = r.party.update(&pads, 2.1, false, false, true);
    assert_eq!(shortcut, [A::Players]);
    r.accept(shortcut);
    assert_eq!(r.current(), Some(Z::Seat(0)));
    assert!(r.party.update(&pads, 2.2, false, false, true).is_empty());
    r.accept([A::Back(0)]);
    r.accept([A::Move(1, 0)]);
    assert_eq!(r.current(), Some(Z::Opponents));
    r.accept([A::Select(0)]);
    assert_eq!(r.page, P::Opponents);
    assert_eq!(r.ai_modes().len(), 9);
    assert_eq!(r.current(), Some(Z::Opponent(0)));
    assert!(!r.commands.contains(&Command::Launch));
    for i in 0..9 {
        let mut pick = r.clone();
        pick.cursor = i;
        pick.accept([A::Select(0)]);
        assert_eq!(pick.page, P::Lobby);
        if i == 0 {
            assert_eq!(pick.plan.game().id, "haloreach");
            assert_eq!(pick.plan.mode().id, "firefight");
            let versus = pick
                .plan
                .rules
                .iter()
                .position(|rule| rule.name == "Versus")
                .unwrap();
            pick.plan.change_rule(versus);
            assert!(pick.offers_opponents());
            pick.act(Z::Opponents);
            assert_eq!(pick.page, P::Opponents);
            pick.accept([A::Select(0)]);
            assert_eq!(pick.plan.rule().name, "Firefight");
        }
        assert!(pick.plan.supports_ai());
        pick.accept([A::Menu(0)]);
        assert!(pick.commands.contains(&Command::Launch), "{i}");
    }
    r.accept([A::Back(0)]);
    r.accept([A::Menu(0)]);
    assert!(
        r.commands.contains(&Command::Launch),
        "to look around alone"
    );
}

/// The scope of the seven games as measured (work/reports/96): a press steps it on, and one that was held for longer than
/// the game's own limit lets go of it at its end, one step back. `levels`: 1 for most weapons, 2 for a sniper rifle.
struct Gun {
    level: u32,
    levels: u32,
    limit: u32,
    down: bool,
    steps: u32,
}
impl Gun {
    fn step(&mut self, zoom: bool) {
        if zoom && !self.down {
            self.level = (self.level + 1) % (self.levels + 1);
            self.steps = 0;
        }
        self.steps += 1;
        if self.down && !zoom && self.steps > self.limit {
            self.level = self.level.saturating_sub(1);
        }
        self.down = zoom;
    }
}

/// A menu opens and closes. With `again` a second one comes after that many steps of play.
fn menus(x: &mut Seat, gun: &mut Gun, now: &mut f64, again: Option<u32>, lt: f32) {
    let menu = |x: &mut Seat, gun: &mut Gun| {
        for _ in 0..3 {
            gun.step(false);
        }
        x.handoff();
    };
    menu(x, gun);
    if let Some(steps) = again {
        aim(x, gun, now, steps, lt, 0);
        menu(x, gun);
    }
}

/// Plays `steps` game steps with this trigger and these buttons. The answer is the last packet.
fn aim(x: &mut Seat, gun: &mut Gun, now: &mut f64, steps: u32, lt: f32, buttons: u16) -> PadState {
    x.device.pad.left_trigger = trigger(lt);
    x.device.pad.buttons = buttons;
    let mut packet = PadState::default();
    for _ in 0..steps {
        *now += 1. / 60.;
        packet = x.route(&PadStyle::default(), *now);
        gun.step(packet.buttons & C::RIGHT_CLICK != 0);
    }
    packet
}

#[test]
fn the_scope_is_in_while_the_trigger_is_held_and_never_after() {
    for (levels, limit) in [(1, 8), (1, 19), (2, 8), (2, 19)] {
        let mut x = Seat::new(device(0));
        let mut gun = Gun {
            level: 0,
            levels,
            limit,
            down: false,
            steps: 0,
        };
        let now = &mut 0.;
        aim(&mut x, &mut gun, now, 5, 0., 0);
        // A quick pull used to leave the scope in, and the next long one took it out.
        for pull in [1, 5, 12, 20, 24, 25, 60, 3, 90] {
            for _ in 0..pull {
                aim(&mut x, &mut gun, now, 1, 1., 0);
                assert_eq!(gun.level, 1, "{pull} steps");
            }
            aim(&mut x, &mut gun, now, 30, 0., 0);
            assert_eq!(gun.level, 0, "after {pull} steps");
        }
        // Two quick ones and a long one, close together.
        for (steps, lt) in [(4, 1.), (4, 0.), (4, 1.), (14, 0.), (30, 1.)] {
            aim(&mut x, &mut gun, now, steps, lt, 0);
        }
        assert_eq!(gun.level, 1);
        // The game takes the scope away when somebody is hit.
        gun.level = 0;
        aim(&mut x, &mut gun, now, 30, 0., 0);
        assert_eq!(gun.level, 0);
        aim(&mut x, &mut gun, now, 30, 1., 0);
        assert_eq!(gun.level, 1);
    }
}

/// While the menu of a match is open the game gets pads at rest (hn-mcc, `session.rs`), and then the time stands still.
#[test]
fn a_menu_right_after_a_pull_does_not_leave_the_scope_in() {
    let guns = [1, 2].map(|levels| [8, 12, 16, 20].map(|limit| (levels, limit)));
    // Once with one menu, then with a second one right after it.
    let again = [
        None,
        Some(0),
        Some(1),
        Some(2),
        Some(3),
        Some(4),
        Some(5),
        Some(8),
    ];
    for ((levels, limit), again) in guns
        .into_iter()
        .flatten()
        .flat_map(|g| again.map(|a| (g, a)))
    {
        for before in 1..=40 {
            let mut x = Seat::new(device(0));
            let mut gun = Gun {
                level: 0,
                levels,
                limit,
                down: false,
                steps: 0,
            };
            let now = &mut 0.;
            aim(&mut x, &mut gun, now, 5, 0., 0);
            aim(&mut x, &mut gun, now, before, 1., 0);
            *now += 20.;
            menus(&mut x, &mut gun, now, again, 1.);
            aim(&mut x, &mut gun, now, 60, 1., 0);
            assert_eq!(
                gun.level, 0,
                "still held, which does not count: {before} {again:?}"
            );
            aim(&mut x, &mut gun, now, 5, 0., 0);
            aim(&mut x, &mut gun, now, 30, 1., 0);
            assert_eq!(gun.level, 1, "{levels} {limit} {before}");
            aim(&mut x, &mut gun, now, 30, 0., 0);
            assert_eq!(gun.level, 0);

            // The same on the way to the closest view, there, and on the way out.
            aim(&mut x, &mut gun, now, 5, 1., C::UP);
            aim(&mut x, &mut gun, now, 24 + before, 1., 0);
            aim(&mut x, &mut gun, now, before.saturating_sub(25), 0., 0);
            menus(&mut x, &mut gun, now, again, 0.);
            aim(&mut x, &mut gun, now, 60, 0., 0);
            assert_eq!(gun.level, 0, "closer: {levels} {limit} {before} {again:?}");
        }
    }
}

#[test]
fn up_on_the_dpad_goes_to_the_closest_view_and_the_game_does_not_hear_of_it() {
    for limit in [8, 19] {
        let mut x = Seat::new(device(0));
        let mut gun = Gun {
            level: 0,
            levels: 2,
            limit,
            down: false,
            steps: 0,
        };
        let now = &mut 0.;
        assert_eq!(aim(&mut x, &mut gun, now, 5, 0., C::UP).buttons, C::UP);
        aim(&mut x, &mut gun, now, 5, 0., 0);
        // At once, long before the first press may end.
        assert_eq!(aim(&mut x, &mut gun, now, 60, 1., C::UP).buttons, 0);
        assert_eq!(gun.level, 2);
        aim(&mut x, &mut gun, now, 60, 1., 0);
        assert_eq!(gun.level, 2);
        // Up once more, and let go of last.
        assert_eq!(aim(&mut x, &mut gun, now, 5, 1., C::UP).buttons, 0);
        assert_eq!(aim(&mut x, &mut gun, now, 40, 0., C::UP).buttons, 0);
        assert_eq!(gun.level, 0);
        aim(&mut x, &mut gun, now, 5, 0., 0);
        assert_eq!(aim(&mut x, &mut gun, now, 5, 0., C::UP).buttons, C::UP);
        // A tap of it, right after the pull and over before its turn comes.
        aim(&mut x, &mut gun, now, 30, 0., 0);
        aim(&mut x, &mut gun, now, 4, 1., 0);
        assert_eq!(aim(&mut x, &mut gun, now, 4, 1., C::UP).buttons & C::UP, 0);
        aim(&mut x, &mut gun, now, 60, 1., 0);
        assert_eq!(gun.level, 2);
        aim(&mut x, &mut gun, now, 40, 0., 0);
        assert_eq!(gun.level, 0);
        // A weapon with one view: out until the next pull, and then as always.
        gun.levels = 1;
        aim(&mut x, &mut gun, now, 60, 1., C::UP);
        aim(&mut x, &mut gun, now, 40, 0., 0);
        assert_eq!(gun.level, 0);
        aim(&mut x, &mut gun, now, 30, 1., 0);
        assert_eq!(gun.level, 1);
        aim(&mut x, &mut gun, now, 40, 0., 0);
        gun.levels = 2;
        // Out of the closest view because of a hit, then as always.
        aim(&mut x, &mut gun, now, 40, 1., 0);
        aim(&mut x, &mut gun, now, 40, 1., C::UP);
        assert_eq!(gun.level, 2);
        gun.level = 0;
        aim(&mut x, &mut gun, now, 40, 0., 0);
        assert_eq!(gun.level, 0);
        aim(&mut x, &mut gun, now, 5, 1., 0);
        assert_eq!(gun.level, 1);
    }
}

#[test]
fn scope_swaps_only_zoom_and_grenade_without_extra_delay_or_cross_talk() {
    let mut x = Seat::new(device(0));
    let mut style = PadStyle::default();
    x.route(&style, 0.);
    x.device.pad.left_trigger = trigger(0.18);
    x.device.pad.right_trigger = trigger(0.68);
    let packet = x.route(&style, 0.001);
    assert_eq!(
        (packet.buttons, packet.left_trigger, packet.right_trigger),
        (128, 0, 173)
    );
    // Twenty looks a second, for half a second.
    for k in 1..=10 {
        x.device.pad.left_trigger = trigger(0.1);
        assert_eq!(x.route(&style, f64::from(k) * 0.05).buttons, 128);
    }
    x.device.pad.left_trigger = trigger(0.);
    assert_eq!(x.route(&style, 0.501).buttons, 0);
    x.device.pad.buttons = C::RIGHT_CLICK;
    let grenade = x.route(&style, 0.502);
    assert_eq!((grenade.buttons, grenade.left_trigger), (0, 255));
    x.device.pad.buttons = 0;
    assert_eq!(x.route(&style, 0.505).left_trigger, 255);
    assert_eq!(x.route(&style, 0.526).left_trigger, 0);
    // A grenade while the scope is in.
    x.device.pad.left_trigger = trigger(1.);
    assert_eq!(x.route(&style, 0.58).buttons, 128);
    x.device.pad.buttons = C::RIGHT_CLICK;
    let both = x.route(&style, 0.6);
    assert_eq!((both.buttons, both.left_trigger), (128, 255));
    x.handoff();
    axes(&mut x.device.pad, [0.; 6]);
    x.device.pad.buttons = 0;
    // Meanwhile the scope that the menu cut short is taken out.
    for k in 0..20 {
        x.route(&style, 0.65 + f64::from(k) * 0.05);
    }
    assert_eq!(x.route(&style, 1.7), PadState::default());
    style.swap_shoulders = true;
    x.device.pad.buttons = C::LB;
    assert_eq!(x.route(&style, 1.8).buttons, 128);
    style.classic_scope = true;
    let classic = x.route(&style, 1.85);
    assert_eq!((classic.buttons, classic.left_trigger), (0, 255));
    x.device.pad.buttons = C::RIGHT_CLICK;
    assert_eq!(x.route(&style, 1.9).buttons, 128);
}

#[test]
fn controller_without_thumb_click_can_use_a_grenade_without_accidental_zoom() {
    let mut cube = device(0);
    cube.name = "Some USB Gamepad".into();
    let mut x = Seat::new(cube);
    let style = PadStyle::default();
    x.route(&style, 0.);
    x.device.pad.buttons = C::LEFT;
    x.device.pad.left_trigger = trigger(0.9);
    let packet = x.route(&style, 0.1);
    assert_eq!((packet.buttons, packet.left_trigger), (0, 255));
    x.device.pad.buttons = 0;
    let held = x.route(&style, 0.15);
    assert_eq!((held.buttons, held.left_trigger), (0, 255));
    x.device.pad.left_trigger = trigger(0.);
    assert_eq!(x.route(&style, 0.16), PadState::default());
    x.device.pad.left_trigger = trigger(0.9);
    let scope = x.route(&style, 0.2);
    assert_eq!((scope.buttons, scope.left_trigger), (128, 0));
}

/// The engines' standard layout has crouch on the left stick's click, zoom on the right one's, and the scores on View. A
/// GameCube controller has none of the three. The usual settings make the right click a grenade.
#[test]
fn a_gamecube_controller_reaches_every_action() {
    let mut cube = device(0);
    cube.name = "GameCube controller".into();
    cube.kind = Some(hn_input::Kind::GameCube);
    let mut x = Seat::new(cube);
    let style = PadStyle::default();
    let mut now = 0.;
    let mut send = |x: &mut Seat, buttons, lt| {
        now += 0.1;
        x.device.pad.buttons = buttons;
        x.device.pad.left_trigger = trigger(lt);
        let p = x.route(&style, now);
        (p.buttons, p.left_trigger)
    };
    for (way, action) in [
        (C::LEFT, (0, 255)),
        (C::DOWN, (C::LEFT_CLICK, 0)),
        (C::RIGHT, (C::VIEW, 0)),
    ] {
        assert_eq!(send(&mut x, 0, 0.), (0, 0));
        // Alone it is what it is on every controller.
        assert_eq!(send(&mut x, way, 0.), (way, 0));
        assert_eq!(send(&mut x, way, 1.), action);
        // The thumb goes back to the stick, and it lasts until the trigger is let go of.
        assert_eq!(send(&mut x, 0, 1.), action);
        assert_eq!(send(&mut x, C::UP, 1.), (action.0 | C::UP, action.1));
        assert_eq!(send(&mut x, 0, 0.), (0, 0));
    }
    assert_eq!(send(&mut x, 0, 1.), (C::RIGHT_CLICK, 0), "the scope");
    // Whoever has the buttons gets nothing else.
    let mut x = Seat::new(device(0));
    send(&mut x, 0, 0.);
    for way in [C::LEFT, C::DOWN, C::RIGHT] {
        assert_eq!(send(&mut x, way, 1.), (way | C::RIGHT_CLICK, 0));
        // The scope needs a moment to go out again.
        for _ in 0..12 {
            send(&mut x, 0, 0.);
        }
    }
    // No other whole controller lacks anything, and this one nothing more.
    use hn_input::{Control as B, Kind as Pad};
    for kind in Pad::ALL.into_iter().filter(|k| !k.is_sideways()) {
        let mut lacks: Vec<_> = B::ALL.to_vec();
        lacks.retain(|b| kind.glyph(*b).is_none());
        let none: &[B] = match kind {
            Pad::GameCube => &[B::View, B::LeftStick, B::RightStick],
            _ => &[],
        };
        assert_eq!(lacks, none, "{kind:?}");
    }
}

/// With L held already, the D-pad is the D-pad: another kind of grenade, say. Also with the usual scope of the engines.
#[test]
fn the_dpad_after_the_trigger_is_nothing_but_the_dpad() {
    use hn_input::Kind as Pad;
    for (kind, classic_scope, swap_shoulders) in [
        (Pad::GameCube, false, false),
        (Pad::GameCube, true, false),
        (Pad::GameCube, true, true),
        (Pad::Generic, true, false),
    ] {
        let mut d = device(0);
        d.kind = Some(kind);
        let mut x = Seat::new(d);
        let style = PadStyle {
            classic_scope,
            swap_shoulders,
            ..PadStyle::default()
        };
        let mut now = 0.;
        let mut send = |x: &mut Seat, way, down: bool| {
            now += 0.2;
            let by_bumper = if down && swap_shoulders { C::LB } else { 0 };
            x.device.pad.buttons = way | by_bumper;
            x.device.pad.left_trigger = trigger(if down && !swap_shoulders { 1. } else { 0. });
            let p = x.route(&style, now);
            (p.buttons, p.left_trigger)
        };
        send(&mut x, 0, false);
        for way in [C::LEFT, C::DOWN, C::RIGHT] {
            for _ in 0..4 {
                send(&mut x, 0, false);
            }
            let held = send(&mut x, 0, true);
            let what = (kind, classic_scope, swap_shoulders, way);
            assert_eq!(send(&mut x, way, true), (held.0 | way, held.1), "{what:?}");
            // The other order still gives what the controller lacks.
            send(&mut x, 0, false);
            send(&mut x, way, false);
            assert_eq!(send(&mut x, way, true).0 & way, 0, "{what:?}");
        }
    }
}

#[test]
fn skulls_and_films_are_reached_with_a_controller() {
    let scratch = Scratch::new("room-films");
    let places = scratch.places();
    let mut r = room();
    r.party = joined(2).0;
    r.now = 2.;
    common::mode(&mut r.plan, "campaign");
    r.act(Z::Field(MatchField::Skulls));
    assert_eq!(r.actions().len(), 30);
    r.accept([A::Select(0)]);
    r.accept([A::Move(0, 1)]);
    r.accept([A::Select(0)]);
    r.accept([A::Move(1, 0)]);
    // Three stand side by side, so one down is three on.
    assert_eq!((r.page, r.cursor), (P::Chooser(MatchField::Skulls), 4));
    r.accept([A::Menu(0)]);
    assert_eq!(r.page, P::Lobby, "Start closes the list and starts nothing");
    assert!(!r.commands.contains(&Command::Launch));
    r.act(Z::More);
    go(&mut r, Z::Field(MatchField::Skulls));
    r.accept([A::Move(1, 0)]);
    assert_eq!(r.plan.skulls().count_ones(), 2);
    r.act(Z::Settings);
    r.adjust(row(Setting::Restore), 1, true);
    assert_eq!(
        r.plan.skulls().count_ones(),
        2,
        "that button is for the screen and sound"
    );

    // Films show up only with the game they belong to.
    assert!(!r.main_nav().contains(&Z::Films));
    let folder = places.private().join("halo4-3");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("a.film"), "x").unwrap();
    r.films = places.films(r.plan.data.games.iter().map(|g| g.id.as_str()));
    assert!(!r.main_nav().contains(&Z::Films));
    common::title(&mut r.plan, "halo4");
    assert!(r.main_nav().contains(&Z::Films));
    r.back();
    r.act(Z::Films);
    assert_eq!(r.actions(), [Z::Film(0)]);
    r.accept([A::Select(0)]);
    assert!(r.commands.contains(&Command::Watch(0)));
    let request = r.film_request(0, &places, SCREEN).unwrap();
    assert_eq!((request.kind, request.players.len()), (Kind::Film, 1));
    assert_eq!(request.film, Some(folder.join("a.film")));
    r.films.push(Film {
        file: "/etc/hosts".into(),
        ..r.films[0].clone()
    });
    assert!(r.film_request(1, &places, SCREEN).is_err());
    assert!(r.film_request(2, &places, SCREEN).is_err());
}

#[test]
fn the_player_who_holds_a_controller_keeps_it_in_the_match() {
    let scratch = Scratch::new("held");
    let mut r = room();
    let mut pads: Vec<_> = (0..3).map(device).collect();
    // A neutral report distinguishes the first press from a button held on arrival.
    assert!(r.party.update(&pads, 0., false, false, true).is_empty());
    // The third controller joins first.
    for (i, place) in [2, 0].into_iter().enumerate() {
        pads[place].pad.buttons = C::SOUTH;
        let t = 1. + i as f64;
        r.party.update(&pads, t, false, false, true);
    }
    let request = r.request(&scratch.places(), SCREEN).unwrap();
    let held: Vec<_> = request.players.iter().map(|s| s.controller).collect();
    assert_eq!(held, [2, 0]);
}

/// macOS calls a DualShock 4 "Wireless Controller", which says nothing.
#[test]
fn the_match_hears_what_kind_each_controller_is() {
    let scratch = Scratch::new("kinds");
    let (mut r, mut pads) = room_of(2);
    pads[0].name = "Wireless Controller".into();
    pads[0].kind = Some(hn_input::Kind::DualShock4);
    look(&mut r, &pads, 3.);
    let request = r.request(&scratch.places(), SCREEN).unwrap();
    let text = request.to_json().unwrap();
    let told: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(told["players"][0]["kind"], "DualShock 4");
    // The second one's kind was never told, so its name has to do.
    assert!(told["players"][1].get("kind").is_none());
}

#[test]
fn a_kind_from_hn_input_beats_the_name() {
    use hn_input::Kind as Pad;
    let of = |kind| Device {
        name: "Gamepad".into(),
        kind: Some(kind),
        ..Default::default()
    };
    let d = of(Pad::JoyConRight);
    // Held sideways its letters are in odd places, so the lowest button is "yes", and is named by its place.
    assert_eq!((d.confirm(), d.confirm_name()), (C::SOUTH, "Bottom"));
    assert_eq!(
        (d.menu_name(), d.short_name().as_str()),
        ("+", "Right Joy-Con")
    );
    let d = of(Pad::Switch2Pro);
    assert_eq!(
        (d.confirm(), d.confirm_name(), d.menu_name()),
        (C::EAST, "A", "+")
    );
    let d = of(Pad::Xbox360);
    assert_eq!((d.menu_name(), d.view_name()), ("Start", "Back"));
    assert_eq!(of(Pad::Generic).short_name(), "Gamepad");
}

#[test]
fn players_get_the_places_whose_lights_they_see() {
    // Hn-input numbers controllers as they connect; the lobby numbers players as they join.
    let mut p = Party::new();
    let mut pads: Vec<_> = (0..4).map(device).collect();
    p.update(&pads, 0., false, false, true);
    for (now, place) in [(1., 2), (2., 0), (3., 3)] {
        pads[place].pad.buttons = C::SOUTH;
        p.update(&pads, now, false, false, true);
        pads[place].pad.buttons = 0;
        p.update(&pads, now + 0.1, false, false, true);
    }
    let names = |p: &Party| -> Vec<_> { p.seats.iter().map(|s| s.device.name.clone()).collect() };
    let before = names(&p);
    let mut real: Vec<_> = pads.iter().map(|d| d.name.clone()).collect();
    for (a, b) in p.settle_places() {
        real.swap(a, b);
    }
    assert_eq!(names(&p), before);
    assert_eq!(real[..3], before);
    assert!(p.seats.iter().enumerate().all(|(i, s)| s.device.place == i));
    assert!(p.settle_places().is_empty());
    // The next look at the controllers finds everybody where they are now.
    for (place, d) in pads.iter_mut().enumerate() {
        d.name.clone_from(&real[place]);
    }
    assert!(p.update(&pads, 4., false, false, true).is_empty());
    assert_eq!(names(&p), before);
}

#[test]
fn the_guide_is_a_page_that_starts_and_ends_its_search() {
    use hn_input::pairing::{Bluetooth, Effect, Method};
    let asked = |r: &mut Room| -> Vec<_> {
        let commands = std::mem::take(&mut r.commands).into_iter();
        commands
            .filter_map(|c| match c {
                Command::Controllers(effect) => Some(effect),
                _ => None,
            })
            .collect()
    };
    let at = |method| Method::ALL.iter().position(|m| *m == method).unwrap();
    let mut room = room();
    room.act(Z::Seat(0));
    assert_eq!(room.page, P::Connect);
    // It listens from the first moment, whatever kind is chosen later.
    assert_eq!(asked(&mut room), [Effect::Listen]);
    room.act(Z::Method(at(Method::Xbox)));
    assert!(!room.actions().contains(&Z::RetryXbox));
    assert_eq!(asked(&mut room), []);
    room.act(Z::Method(at(Method::Switch2)));
    room.back();
    // However the page is left, it ends.
    room.open(P::Settings);
    assert_eq!(asked(&mut room), [Effect::StopLooking]);
    assert!(!room.controllers(vec![], Bluetooth::On));
    // Not in a match.
    room.in_game = true;
    room.act(Z::Connect);
    assert_ne!(room.page, P::Connect);
}

#[test]
fn restart_and_leaving_a_match_need_the_button_held() {
    for (zone, command) in [(Z::Restart, Command::Restart), (Z::Finish, Command::Leave)] {
        let (mut r, mut pads) = menu_of(2);
        go(&mut r, zone);
        // A tap does nothing, and says what would.
        pads[0].pad.buttons = C::SOUTH;
        look(&mut r, &pads, 5.);
        assert_eq!(r.hold_fraction(), Some((zone, 0.)));
        pads[0].pad.buttons = 0;
        look(&mut r, &pads, 5.2);
        assert!(take(&mut r).is_empty() && r.hold_fraction().is_none());
        assert!(r.notice.contains("Hold button to confirm."));
        // The ring fills up, and then it is done, once.
        pads[0].pad.buttons = C::SOUTH;
        look(&mut r, &pads, 6.);
        look(&mut r, &pads, 6. + HOLD / 2.);
        let (held, how_far) = r.hold_fraction().unwrap();
        assert!(held == zone && (how_far - 0.5).abs() < 0.01 && r.is_moving());
        assert!(take(&mut r).is_empty());
        look(&mut r, &pads, 6.01 + HOLD);
        assert_eq!(take(&mut r), [command]);
        look(&mut r, &pads, 8.);
        assert!(take(&mut r).is_empty());
    }
    // Moving away lets go of it.
    let (mut r, mut pads) = menu_of(1);
    go(&mut r, Z::Finish);
    pads[0].pad.buttons = C::SOUTH;
    look(&mut r, &pads, 5.);
    r.accept([A::Move(0, -1)]);
    look(&mut r, &pads, 7.);
    assert!(take(&mut r).is_empty());
}

#[test]
fn the_menu_of_a_match_changes_the_volume_and_the_controls() {
    let (mut r, _) = menu_of(2);
    assert_eq!(r.actions()[..2], [Z::Resume, Z::Volume]);
    r.accept([A::Move(0, 1)]);
    r.accept([A::Move(1, 0)]);
    assert_eq!(take(&mut r), [Command::Volume(80), Command::Save]);
    r.accept([A::Move(-1, 0)]);
    r.accept([A::Move(-1, 0)]);
    assert_eq!(r.plan.options.volume, 70);
    r.plan.options.volume = 100;
    take(&mut r);
    r.accept([A::Move(1, 0)]);
    assert!(take(&mut r).is_empty(), "it is as loud as it gets");
    // Y goes to the controls of whoever pressed it. They are kept when the page is left.
    r.accept([A::North(1)]);
    assert_eq!((r.page, r.seat), (P::Controls, 1));
    r.adjust(1, 1, false);
    assert!(r.plan.options.pads[1].invert && !r.plan.options.pads[0].invert);
    take(&mut r);
    r.accept([A::Back(1)]);
    assert_eq!(r.current(), Some(Z::Controls));
    assert!(take(&mut r).contains(&Command::Save));
    go(&mut r, Z::Resume);
    assert_eq!(r.current(), Some(Z::Resume));
    r.accept([A::Select(0)]);
    assert_eq!(take(&mut r), [Command::Resume]);
}

#[test]
fn a_match_goes_on_without_a_missing_player_by_name() {
    let (mut r, mut pads) = menu_of(3);
    let first = |r: &Room| r.menu_items()[0].0.clone();
    assert_eq!(first(&r), "Resume");
    pads.remove(1);
    look(&mut r, &pads, 5.);
    assert_eq!(first(&r), "Play without P2");
}

/// Somebody's controller goes off in a fight, and the others are still jumping, shooting and hitting.
#[test]
fn whoever_still_plays_ends_nothing_on_the_page_that_opens() {
    let (mut r, mut pads) = room_of(4);
    r.in_game = true;
    look(&mut r, &pads, 3.);
    let seats = |r: &Room| -> Vec<_> { r.party.seats.iter().map(|s| s.device.place).collect() };
    let before = seats(&r);
    pads.remove(3);
    look(&mut r, &pads, 3.1);
    assert!(r.show_menu && r.page == P::Match);
    let all = [
        C::SOUTH,
        C::EAST,
        C::WEST,
        C::NORTH,
        C::LB,
        C::DOWN,
        C::UP,
        C::START,
    ];
    let (mut now, mut dice) = (3.1, 7_u32);
    // Four presses a second for five minutes, each player with their own buttons.
    for n in 0..1200 {
        for pad in &mut pads {
            dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            pad.pad.buttons = all[(dice >> 16) as usize % all.len()];
        }
        now += 0.12;
        look(&mut r, &pads, now);
        pads.iter_mut().for_each(|p| p.pad.buttons = 0);
        now += 0.13;
        look(&mut r, &pads, now);
        for command in take(&mut r) {
            use Command::*;
            let ends = matches!(
                command,
                Restart | Leave | Quit | Reorder(_) | Erase(_) | Resume
            );
            assert!(!ends, "{command:?} after {n} presses");
        }
        assert!(r.show_menu && seats(&r) == before);
    }
}

#[test]
fn quit_and_restore_are_held_too() {
    let (mut r, mut pads) = room_of(1);
    r.act(Z::Settings);
    r.cursor = row(Setting::Quit);
    assert!(r.needs_hold(Z::Row(r.cursor)));
    pads[0].pad.buttons = C::SOUTH;
    look(&mut r, &pads, 3.);
    assert!(take(&mut r).is_empty());
    look(&mut r, &pads, 3.1 + HOLD);
    assert_eq!(take(&mut r), [Command::Quit]);
    // Left and right do nothing on it.
    r.move_by(1, 0);
    assert!(take(&mut r).is_empty());
    // No line without an effect.
    let names: Vec<_> = Setting::ALL.iter().map(|s| s.name()).collect();
    assert!(!names.contains(&"Display") && !names.contains(&"Show frame rate"));
}

#[test]
fn a_player_is_removed_only_by_holding() {
    let (mut r, mut pads) = room_of(2);
    r.act(Z::Controls);
    r.seat = 1;
    go(&mut r, Z::Row(7));
    pads[0].pad.buttons = C::SOUTH;
    look(&mut r, &pads, 3.);
    pads[0].pad.buttons = 0;
    look(&mut r, &pads, 3.2);
    assert!(!take(&mut r).contains(&Command::Erase(1)), "one tap");
    pads[0].pad.buttons = C::SOUTH;
    look(&mut r, &pads, 4.);
    look(&mut r, &pads, 4.1 + HOLD);
    assert!(take(&mut r).contains(&Command::Erase(1)));
}

#[test]
fn a_film_has_no_forge_map_to_save() {
    let (mut r, _) = menu_of(1);
    mode(&mut r.plan, "forge");
    let saves = |r: &Room| r.menu_items().iter().any(|(_, z)| *z == Z::SaveMap);
    assert!(saves(&r));
    r.film = true;
    assert!(!saves(&r));
}

#[test]
fn a_seat_is_left_only_by_holding_view_in_the_lobby() {
    let (mut r, mut pads) = room_of(3);
    pads[1].pad.buttons = C::VIEW;
    look(&mut r, &pads, 3.);
    look(&mut r, &pads, 3.4);
    assert!((r.party.leave_fraction(1, r.now) - 0.5).abs() < 0.01 && r.is_moving());
    pads[1].pad.buttons = 0;
    look(&mut r, &pads, 3.5);
    assert_eq!(
        (r.party.seats.len(), r.party.leave_fraction(1, 3.5)),
        (3, 0.)
    );
    // Not on another page.
    r.act(Z::Settings);
    r.tick();
    pads[1].pad.buttons = C::VIEW;
    look(&mut r, &pads, 4.);
    look(&mut r, &pads, 6.);
    assert_eq!(r.party.seats.len(), 3);
    pads[1].pad.buttons = 0;
    look(&mut r, &pads, 6.1);
    r.back();
    look(&mut r, &pads, 6.2);
    pads[1].pad.buttons = C::VIEW;
    look(&mut r, &pads, 7.);
    look(&mut r, &pads, 7.01 + HOLD);
    let left: Vec<_> = r.party.seats.iter().map(|s| s.device.place).collect();
    assert_eq!(left, [0, 2]);
}

#[test]
fn a_match_that_loads_is_stopped_by_holding_back() {
    let (mut r, mut pads) = room_of(2);
    r.in_game = true;
    r.busy_text = "Loading…".into();
    pads[1].pad.buttons = C::EAST;
    look(&mut r, &pads, 3.);
    look(&mut r, &pads, 3.4);
    assert!((r.cancel_fraction() - 0.5).abs() < 0.01 && take(&mut r).is_empty());
    look(&mut r, &pads, 3.01 + HOLD);
    assert_eq!(take(&mut r), [Command::Leave]);
    // Once it is on the screen, that button belongs to the game.
    r.busy_text.clear();
    look(&mut r, &pads, 6.);
    look(&mut r, &pads, 9.);
    assert!(take(&mut r).is_empty() && r.cancel_fraction() == 0.);
}

#[test]
fn one_player_builds_in_forge_and_looks_around_alone() {
    let scratch = Scratch::new("alone");
    let places = scratch.places();
    let (mut r, _) = room_of(1);
    assert!(r.offers_opponents());
    assert_eq!(r.request(&places, SCREEN).unwrap().players.len(), 1);
    common::mode(&mut r.plan, "forge");
    // Nobody to fight is missing in Forge.
    assert!(!r.offers_opponents());
    r.act(Z::Play);
    assert!(r.commands.contains(&Command::Launch));
    assert_eq!(r.request(&places, SCREEN).unwrap().kind, Kind::Forge);
}

#[test]
fn the_lobby_offers_to_go_on_with_a_mission() {
    let scratch = Scratch::new("go-on");
    let places = scratch.places();
    let (mut r, _) = room_of(2);
    assert!(!r.main_nav().contains(&Z::Continue));
    let saved = Progress {
        game: "halo3".into(),
        map: r.plan.game().modes[..]
            .iter()
            .find(|m| m.id == "campaign")
            .unwrap()
            .maps[2]
            .id,
        insertion: 0,
        mission: -1,
        players: 2,
        difficulty: 3,
        skulls: 0,
        ..Progress::default()
    };
    places.note(&saved).unwrap();
    fs::write(places.saved_game(&saved.name()), "x").unwrap();
    r.progress = places.progress();
    assert_eq!(r.rows()[1][1], Z::Continue);
    let name = r.resumable_name().unwrap().to_owned();
    // It belongs to its own game.
    r.accept([A::Shoulder(1)]);
    assert!(!r.main_nav().contains(&Z::Continue));
    r.accept([A::Shoulder(-1)]);
    r.act(Z::Continue);
    assert!(r.commands.contains(&Command::Continue));
    let request = r.continue_request(&places, SCREEN).unwrap();
    assert_eq!(request.resume, Some(places.saved_game(&saved.name())));
    assert_eq!((request.map, request.difficulty), (Some(saved.map), 3));
    assert_eq!(r.plan.level().name, name);
    // With somebody more it says why not.
    r.party = joined(3).0;
    assert!(r.continue_request(&places, SCREEN).is_err());
}

#[test]
fn the_map_picker_has_pages_and_favourites() {
    let (mut r, _) = room_of(2);
    r.act(Z::Field(MatchField::Map));
    assert_eq!((r.page, r.shelf), (P::Chooser(MatchField::Map), Shelf::All));
    assert_eq!(
        r.shelves()[..3],
        [Shelf::Recent, Shelf::Favourites, Shelf::All]
    );
    r.accept([A::Move(1, 0)]);
    r.accept([A::Move(0, 1)]);
    let chosen = r.current().unwrap();
    let Z::Choice(map) = chosen else { panic!() };
    r.accept([A::North(0)]);
    assert!(r.plan.is_favourite(map) && take(&mut r).contains(&Command::Save));
    r.accept([A::Shoulder(-1)]);
    assert_eq!((r.shelf, r.actions()), (Shelf::Favourites, vec![chosen]));
    r.accept([A::Select(0)]);
    assert_eq!((r.page, r.plan.map_id), (P::Lobby, map));
    assert_eq!(r.current(), Some(Z::Play));
    // Off the list again, and an empty page does nothing.
    r.act(Z::Field(MatchField::Map));
    r.act(Z::Shelf(Shelf::Favourites));
    r.accept([A::North(0)]);
    assert!(r.actions().is_empty() && r.current().is_none());
    r.accept([A::Select(0)]);
    r.accept([A::Move(0, 1)]);
    assert_eq!(r.page, P::Chooser(MatchField::Map));
    // What was played last comes first, and the page opens there when there are enough.
    r.back();
    for i in [4, 5, 6, 7] {
        r.plan.change_map(i);
        r.plan.note_played();
    }
    r.act(Z::Field(MatchField::Map));
    assert_eq!((r.shelf, r.shown_maps()), (Shelf::Recent, vec![7, 6, 5, 4]));
    assert_eq!(r.current(), Some(Z::Choice(7)));
}

#[test]
fn places_are_chosen_anew_and_settings_go_with_the_player() {
    let (mut r, mut pads) = room_of(2);
    r.plan.options.pads[0].invert = true;
    r.act(Z::ChangePlaces);
    assert_eq!(r.page, P::ChangePlaces);
    assert_eq!(take(&mut r), [Command::Reorder(true)]);
    // Hn-input has everybody stand up. Nobody is called missing for it.
    let gone: Vec<Device> = vec![];
    look(&mut r, &gone, 3.);
    assert_eq!((r.seated_anew(), r.page), (Some(0), P::ChangePlaces));
    // Now they press the other way round: places 0 and 1 change hands.
    pads.reverse();
    for (place, d) in pads.iter_mut().enumerate() {
        d.place = place;
    }
    look(&mut r, &pads[..1], 4.);
    assert_eq!(r.seated_anew(), Some(1));
    look(&mut r, &pads, 5.);
    look(&mut r, &pads, 6.);
    assert_eq!(r.page, P::Lobby);
    assert!(take(&mut r).contains(&Command::Reorder(false)));
    let inverted: Vec<_> = r.plan.options.pads.iter().map(|p| p.invert).collect();
    assert_eq!(inverted, [false, true, false, false]);
    // Whoever does not press stays. The page never waits for ever.
    r.act(Z::ChangePlaces);
    look(&mut r, &gone, 7.);
    look(&mut r, &gone, 40.);
    assert_eq!(r.page, P::Lobby);
    // One player has nobody to change with.
    let (mut r, _) = room_of(1);
    assert!(!r.main_nav().contains(&Z::ChangePlaces));
    r.act(Z::ChangePlaces);
    assert_eq!(r.page, P::Lobby);
}

/// How sensitive each player's stick is, to tell the settings apart.
fn feel(r: &Room) -> Vec<i32> {
    r.plan.options.pads.iter().map(|p| p.sensitivity).collect()
}

#[test]
fn whoever_leaves_takes_nobody_elses_settings_along() {
    let (mut r, mut pads) = room_of(4);
    for (pad, value) in r.plan.options.pads.iter_mut().zip([60, 70, 80, 90]) {
        pad.sensitivity = value;
    }
    // Players 2 and 3 leave in the same moment.
    for i in [1, 2] {
        pads[i].pad.buttons = C::VIEW;
    }
    look(&mut r, &pads, 3.);
    look(&mut r, &pads, 3.1 + HOLD);
    assert_eq!(r.party.seats.len(), 2);
    assert_eq!(feel(&r)[..2], [60, 90]);
    assert!(take(&mut r).contains(&Command::Save));
    // Player 1 leaves too, and comes back as player 2.
    for d in &mut pads {
        d.pad.buttons = 0;
    }
    look(&mut r, &pads, 5.);
    pads[0].pad.buttons = C::VIEW;
    look(&mut r, &pads, 6.);
    look(&mut r, &pads, 6.1 + HOLD);
    assert_eq!(feel(&r)[..1], [90]);
    pads[0].pad.buttons = 0;
    look(&mut r, &pads, 8.);
    pads[0].pad.buttons = C::SOUTH;
    look(&mut r, &pads, 9.);
    assert_eq!(r.party.seats.len(), 2);
    assert_eq!(feel(&r)[..2], [90, 60]);
    let mut all = feel(&r);
    all.sort_unstable();
    assert_eq!(all, [60, 70, 80, 90], "nothing is lost");
}

/// Everybody is still pressing buttons for the game when its menu opens. A is jump and B is melee.
#[test]
fn a_press_for_the_game_does_not_answer_the_menu_that_has_just_opened() {
    // Player 2's controller dies. Nobody may go on without them by accident.
    for button in [C::SOUTH, C::EAST, C::START] {
        for after in [0.3, 0.6, 5.] {
            let (mut r, mut pads) = room_of(2);
            r.in_game = true;
            look(&mut r, &pads, 3.);
            pads.pop();
            look(&mut r, &pads, 4.);
            assert!(r.show_menu && r.party.missing() == Some(1));
            pads[0].pad.buttons = button;
            look(&mut r, &pads, 4. + after);
            pads[0].pad.buttons = 0;
            look(&mut r, &pads, 4.1 + after);
            look(&mut r, &pads, 4.2 + after);
            assert!(take(&mut r).is_empty(), "{button:x} after {after}");
            assert!(r.show_menu && r.page == P::Match);
        }
    }
    // It takes holding the button, once the menu has been there for a moment.
    let (mut r, mut pads) = room_of(2);
    r.in_game = true;
    look(&mut r, &pads, 3.);
    pads.pop();
    look(&mut r, &pads, 4.);
    pads[0].pad.buttons = C::SOUTH;
    look(&mut r, &pads, 6.);
    look(&mut r, &pads, 6.1 + HOLD);
    assert_eq!(take(&mut r), [Command::Resume]);

    // Player 2 opens it. Player 1 is still jumping, and player 2 may close it at once.
    let (mut r, mut pads) = room_of(2);
    r.in_game = true;
    look(&mut r, &pads, 3.);
    for (buttons, now) in [(C::START, 4.), (0, 4.1)] {
        pads[1].pad.buttons = buttons;
        look(&mut r, &pads, now);
    }
    assert!(r.show_menu);
    for (button, now) in [(C::SOUTH, 4.4), (C::EAST, 4.6), (C::NORTH, 4.8)] {
        pads[0].pad.buttons = button;
        look(&mut r, &pads, now);
        pads[0].pad.buttons = 0;
        look(&mut r, &pads, now + 0.1);
    }
    assert!(take(&mut r).is_empty() && r.page == P::Match);
    pads[1].pad.buttons = C::SOUTH;
    look(&mut r, &pads, 4.95);
    assert_eq!(take(&mut r), [Command::Resume]);
}

/// "Play without P3" is a yes to that and to nothing else.
#[test]
fn going_on_without_somebody_starts_anew_when_somebody_else_is_missing() {
    let holding = |gone: usize| {
        let (mut r, all) = room_of(3);
        r.in_game = true;
        look(&mut r, &all, 3.);
        let mut pads = all.clone();
        pads.remove(gone);
        look(&mut r, &pads, 4.);
        pads[0].pad.buttons = C::SOUTH;
        look(&mut r, &pads, 6.);
        assert!(take(&mut r).is_empty() || r.show_menu);
        (r, all, pads)
    };
    // Player 3 is back, and player 1 lets go.
    let (mut r, mut all, _) = holding(2);
    all[0].pad.buttons = C::SOUTH;
    look(&mut r, &all, 6.3);
    assert_eq!(r.notice, "P3 connected.");
    all[0].pad.buttons = 0;
    look(&mut r, &all, 6.4);
    assert_eq!(r.notice, "P3 connected.");
    assert!(r.show_menu && !take(&mut r).contains(&Command::Resume));
    // Another player's controller goes too, before or after the first one's seat.
    for (gone, too) in [(2, 1), (1, 1)] {
        let (mut r, _, mut pads) = holding(gone);
        pads.remove(too);
        look(&mut r, &pads, 6.1 + HOLD / 2.);
        look(&mut r, &pads, 6.2 + HOLD);
        look(&mut r, &pads, 6.2 + HOLD * 2.);
        assert!(!take(&mut r).contains(&Command::Resume), "{gone}");
        for (buttons, now) in [(0, 9.), (C::SOUTH, 9.1), (C::SOUTH, 9.2 + HOLD)] {
            pads[0].pad.buttons = buttons;
            look(&mut r, &pads, now);
        }
        assert!(take(&mut r).contains(&Command::Resume), "{gone}");
    }
}

/// The signs on the page are those of the controller that this gives.
#[test]
fn the_signs_are_those_of_whoever_uses_the_menu() {
    let place = |r: &Room| r.live_pad().unwrap().place;
    let (mut r, mut pads) = room_of(2);
    let mut press = |r: &mut Room, i: usize, buttons, now: f64| {
        pads[i].pad.buttons = buttons;
        look(r, &pads, now);
        pads[i].pad.buttons = 0;
        look(r, &pads, now + 0.1);
    };
    // Nothing but "yes" counted. On the lobby Y opens the controls, and B goes back.
    let mut now = 3.;
    for (i, button) in [
        (1, C::DOWN),
        (0, C::RIGHT),
        (1, C::RB),
        (0, C::WEST),
        (1, C::NORTH),
        (0, C::EAST),
        (1, C::SOUTH),
    ] {
        press(&mut r, i, button, now);
        assert_eq!(place(&r), i, "{button:x}");
        now += 1.;
    }
    // A match's menu begins without any memory of who pressed what.
    let (mut r, _) = room_of(2);
    r.last_input_pad = None;
    r.in_game = true;
    press(&mut r, 1, C::START, 20.);
    assert!(r.show_menu);
    assert_eq!(place(&r), 1);
    // Player 1 is still jumping: it is not theirs yet.
    press(&mut r, 0, C::SOUTH, 20.5);
    assert_eq!(place(&r), 1);
    press(&mut r, 0, C::DOWN, 22.);
    assert_eq!(place(&r), 0);
}

#[test]
fn an_empty_battery_is_named_once() {
    let (mut r, mut pads) = room_of(2);
    let charge = |percent, charging| Some(Charge { percent, charging });
    pads[1].battery = charge(16, false);
    look(&mut r, &pads, 3.);
    assert!(r.notice.is_empty());
    pads[1].battery = charge(15, false);
    look(&mut r, &pads, 4.);
    assert_eq!(r.notice, "P2 low battery (15%).");
    r.notice.clear();
    pads[1].battery = charge(14, false);
    look(&mut r, &pads, 5.);
    assert!(r.notice.is_empty());
    // On a cable it is fine.
    pads[0].battery = charge(3, true);
    look(&mut r, &pads, 6.);
    assert!(r.notice.is_empty());
}

#[test]
fn a_battery_that_ran_low_during_play_is_named_in_the_match_menu() {
    let (mut r, mut pads) = room_of(2);
    r.in_game = true;
    pads[1].battery = Some(Charge {
        percent: 9,
        charging: false,
    });
    for now in [3., 4., 60.] {
        look(&mut r, &pads, now);
        assert!(r.notice.is_empty());
    }
    for (buttons, now) in [(C::START, 61.), (0, 61.1)] {
        pads[0].pad.buttons = buttons;
        look(&mut r, &pads, now);
    }
    assert!(r.show_menu);
    assert_eq!(r.notice, "P2 low battery (9%).");
    assert!(r.notice_until > r.now);
}

#[test]
fn half_a_pair_of_joy_cons_is_told_so() {
    let mut r = room();
    let mut half = device(0);
    half.name = "Joy-Con (L)".into();
    half.kind = Some(hn_input::Kind::JoyConLeft);
    look(&mut r, std::slice::from_ref(&half), 0.);
    half.pad.buttons = C::SOUTH;
    look(&mut r, &[half], 1.);
    assert!(r.notice.contains("both Joy-Cons"), "{}", r.notice);
}

#[test]
fn the_first_page_leads_to_the_lobby_with_any_button() {
    let mut r = room();
    r.open(P::Setup);
    assert_eq!(r.current(), Some(Z::SetUp));
    let mut pad = device(0);
    look(&mut r, std::slice::from_ref(&pad), 0.);
    pad.pad.buttons = C::SOUTH;
    r.commands.clear();
    look(&mut r, &[pad], 1.);
    assert_eq!((r.page, r.party.seats.len()), (P::Lobby, 1));
    assert!(take(&mut r).contains(&Command::SetUp));
}

#[test]
fn only_choices_that_exist_are_shown() {
    let (mut r, _) = room_of(1);
    // One mode only: ODST has no versus mode.
    common::title(&mut r.plan, "halo3odst");
    for mode in 0..r.plan.game().modes.len() {
        r.plan.change_mode(mode);
        for field in r.plan.fields() {
            let count = r.plan.choices(field).len();
            assert!(count > 1, "{field:?} has {count}");
        }
    }
    assert_eq!(Options::default().pads.len(), 4);
    // The bumpers change the game from every row of the lobby.
    for zone in [Z::Play, Z::More, Z::Seat(2), Z::Settings] {
        r.focus = zone;
        let before = r.plan.game_id;
        r.accept([A::Shoulder(1)]);
        assert_ne!(r.plan.game_id, before);
        assert_eq!(r.page, P::Lobby);
    }
}

#[test]
fn every_missions_checkpoint_can_be_gone_on_with_by_choosing_that_mission() {
    let (mut r, _) = room_of(1);
    common::mode(&mut r.plan, "campaign");
    let maps: Vec<i32> = r.plan.maps.iter().map(|m| m.id).collect();
    let saved = |map| Progress {
        game: "halo3".into(),
        map,
        insertion: 0,
        mission: -1,
        players: 1,
        difficulty: 1,
        skulls: 0,
        ..Progress::default()
    };
    // Newest first, as `Places::progress` gives them.
    r.progress = vec![saved(maps[5]), saved(maps[2])];
    for (chosen, offered) in [(2, 2), (5, 5), (3, 5)] {
        r.plan.change_map(chosen);
        let name = r.plan.maps[offered].name.clone();
        assert_eq!(
            r.resumable_name(),
            Some(&*name),
            "mission {chosen} is chosen"
        );
    }
}

#[test]
fn double_menu_joins_without_starting_and_the_other_controller_can_still_play() {
    let mut r = room();
    let mut pads = [device(0), device(1)];
    pads[1].name = pads[0].name.clone();
    pads[1].twin = 1;
    pads[1].pad.buttons = C::START;
    look(&mut r, &pads, 1.);
    pads[1].pad.buttons = 0;
    look(&mut r, &pads, 1.1);
    pads[1].pad.buttons = C::START;
    look(&mut r, &pads, 1.3);
    assert!(!r.is_starting());
    pads[1].pad.buttons = 0;
    look(&mut r, &pads, 2.);
    assert!(!take(&mut r).contains(&Command::Launch));
    pads[0].pad.buttons = C::NORTH;
    look(&mut r, &pads, 2.2);
    assert_eq!(r.party.seats[0].device.place, 1);
    assert_eq!(r.party.seats[1].device.place, 0);
    look(&mut r, &pads[..1], 2.3);
    assert_eq!(r.party.missing(), Some(0));
    look(&mut r, &pads, 2.5);
    assert!(r.party.ready());
    pads[0].pad.buttons = C::START;
    look(&mut r, &pads, 3.6);
    assert!(take(&mut r).contains(&Command::Launch));
}

#[test]
fn surprise_me_is_the_first_map_and_previews_a_different_choice() {
    let (mut r, _) = room_of(2);
    r.act(Z::Field(MatchField::Map));
    assert_eq!(r.actions().first(), Some(&Z::Random));
    let before = r.plan.map_id;
    r.cursor = 0;
    r.activate_current();
    assert!(matches!(r.current(),Some(Z::Choice(i)) if i!=before));
    assert_eq!(r.plan.map_id, before);
    r.activate_current();
    assert_ne!(r.plan.map_id, before);
}

#[test]
fn press_opens_the_native_menu_and_fresh_input_is_not_lost() {
    let (mut r, mut pads) = room_of(2);
    r.in_game = true;
    r.party.menu_on_press();
    pads[0].pad.buttons = C::START;
    look(&mut r, &pads, 3.);
    assert!(r.show_menu);
    pads[0].pad.buttons |= C::DOWN;
    look(&mut r, &pads, 3.05);
    assert_eq!(r.current(), Some(Z::Volume));
    pads[0].pad.buttons = 0;
    look(&mut r, &pads, 3.1);
    assert!(!r.commands.contains(&Command::Resume));
}

#[test]
fn a_short_press_only_lights_the_controller_test_and_a_hold_leaves() {
    let (mut r, mut pads) = room_of(2);
    r.act(Z::Seat(0));
    let before = r.plan.saved();
    for i in 0..5 {
        pads[0].pad.buttons = [C::START, C::EAST, C::NORTH, C::WEST, C::SOUTH][i];
        look(&mut r, &pads, 3. + i as f64 * 0.3);
        pads[0].pad.buttons = 0;
        look(&mut r, &pads, 3.1 + i as f64 * 0.3);
        assert!(r.testing());
    }
    assert_eq!(r.plan.saved(), before);
    pads[0].pad.buttons = C::EAST;
    look(&mut r, &pads, 5.);
    look(&mut r, &pads, 5.79);
    assert!(r.testing());
    look(&mut r, &pads, 5.81);
    assert_eq!(r.page, P::Lobby);
    assert!(take(&mut r).iter().all(|c| *c == Command::Save));
}

#[test]
fn the_press_that_discovered_a_pad_joins_exactly_once() {
    for kind in [hn_input::Kind::Generic, hn_input::Kind::GameCube] {
        for button in [C::SOUTH, C::START, C::VIEW] {
            let mut r = room();
            let mut pad = device(0);
            pad.kind = Some(kind);
            pad.admitted_by_press = true;
            pad.pad.buttons = button;
            for t in [1., 1.05, 1.2] {
                look(&mut r, std::slice::from_ref(&pad), t);
            }
            pad.pad.buttons = 0;
            look(&mut r, &[pad], 1.3);
            assert_eq!(r.party.seats.len(), usize::from(button != C::VIEW));
            assert!(!r.is_starting() && !r.in_game);
        }
    }
}
#[test]
fn a_join_consumes_the_entire_press_including_direction_repeat() {
    for (button, left_trigger, right_trigger) in [
        C::UP,
        C::DOWN,
        C::LEFT,
        C::RIGHT,
        C::LEFT_CLICK,
        C::RIGHT_CLICK,
        C::LB,
        C::RB,
        C::SOUTH,
        C::EAST,
        C::WEST,
        C::NORTH,
        C::START,
        C::START | C::RIGHT | C::SOUTH,
    ]
    .into_iter()
    .map(|b| (b, 0, 0))
    .chain([(0, 200, 0), (0, 0, 200)])
    {
        let mut r = room();
        let mut pads = [device(0)];
        let before = r.plan.saved();
        look(&mut r, &pads, 1.);
        pads[0].pad = PadState {
            buttons: button,
            left_trigger,
            right_trigger,
            ..Default::default()
        };
        for t in [1.1, 1.3, 2.6] {
            look(&mut r, &pads, t);
        }
        assert_eq!(r.party.seats.len(), 1, "{button:x}");
        assert_eq!(
            (r.page, r.current(), r.is_starting()),
            (P::Lobby, Some(Z::Play), false)
        );
        assert_eq!(r.plan.saved(), before);
        assert!(!r.commands.iter().any(|c| matches!(c, Command::Launch)));
    }
    let mut party = Party::new();
    let mut pads = [device(0)];
    pads[0].pad.buttons = C::RB;
    assert!(party.update(&pads, 0., false, false, true).is_empty());
    pads[0].pad.buttons = C::VIEW | 0x0400 | 0x0800;
    pads[0].pad.left_x = 32000;
    assert!(party.update(&pads, 1., false, false, true).is_empty());
    pads[0].pad.buttons = C::START;
    pads[0].pad.right_trigger = 192;
    assert!(party.update(&pads, 2., false, false, false).is_empty());
    assert!(party.update(&pads, 3., false, false, true).is_empty());
    assert!(party.seats.is_empty());
    pads[0].pad.buttons |= C::RIGHT;
    assert_eq!(party.update(&pads, 4., false, false, true), [A::Join(0)]);
}

#[test]
fn hold_menu_opens_the_list_and_back_returns_to_the_lobby() {
    let (mut r, mut pads) = room_of(2);
    r.act(Z::Seat(1));
    pads[1].pad.buttons = C::START;
    look(&mut r, &pads, 3.);
    look(&mut r, &pads, 3. + HOLD + 0.01);
    assert!(!r.inspecting());
    assert_eq!((r.seat, r.current()), (1, Some(Z::Row(0))));
    assert_eq!(
        &r.actions()[..5],
        &[Z::Row(0), Z::Row(1), Z::Row(2), Z::Name, Z::Row(3)]
    );
    pads[1].pad.buttons = 0;
    look(&mut r, &pads, 4.);
    pads[1].pad.buttons = C::EAST;
    look(&mut r, &pads, 4.1);
    assert_eq!(r.page, P::Lobby);
}

#[test]
fn old_drift_values_stay_exact_until_edited_and_vibration_pulses_once() {
    for (mut r, _) in [room_of(2), menu_of(2)] {
        r.act(Z::Controls);
        r.seat = 1;
        for old in 0..=30 {
            r.plan.options.pads[1].dead_zone = old;
            let (label, step) = match old {
                0 => ("Off", 0),
                1..=10 => ("Low", 10),
                11..=20 => ("Medium", 20),
                _ => ("High", 30),
            };
            assert_eq!(r.pad_values()[6], label);
            assert_eq!(r.plan.options.pads[1].dead_zone, old);
            go(&mut r, Z::Row(6));
            r.move_by(1, 0);
            assert_eq!(r.plan.options.pads[1].dead_zone, (step + 10).min(30));
        }
        r.plan.options.pads[1].vibration = true;
        r.act(Z::Row(3));
        assert_eq!(r.motor_pulses(), [false; 4]);
        r.act(Z::Row(3));
        assert_eq!(r.motor_pulses(), [false, true, false, false]);
        r.now += 0.13;
        assert_eq!(r.motor_pulses(), [false; 4]);
    }
}
