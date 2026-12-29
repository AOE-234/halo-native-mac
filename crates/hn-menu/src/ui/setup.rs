//! The pages that are seen once or seldom: what macOS is going to ask, changing places, and getting ready.
use super::{Board, draw::*, native::*};
use crate::{Desk, PadLabels, Stage, Zone};
use hn_input::pairing::Bluetooth;

impl Canvas<'_> {
    /// The first start. No controller can answer macOS's own questions, so they are named here, before anybody plays.
    pub(super) fn setup(&mut self) {
        let room = self.room;
        self.image("logo", r(649, 60, 238, 58), true);
        let title = "Two questions from your Mac";
        label(title, r(LEFT, 138, WIDE, 70), heading(56).center(), TEXT);
        let note =
            "For these you need the mouse. Your Mac may ask again after a new version of Halo.";
        label(note, r(LEFT, 208, WIDE, 40), small(26).center(), SECONDARY);
        self.describe(r(LEFT, 138, WIDE, 110), format!("{title}. {note}"));
        let (state, color) = match room.connecting.bluetooth {
            Bluetooth::On => ("Allowed", GREEN),
            Bluetooth::Asking => ("Your Mac is asking now. Click Allow.", GOLD),
            Bluetooth::Off => ("Bluetooth is off. That is fine with a cable.", SECONDARY),
            Bluetooth::Denied => (
                "Not allowed. Only Switch 2 controllers need a cable now.",
                SECONDARY,
            ),
            Bluetooth::NotPossible => ("Not needed with this copy of the app.", SECONDARY),
            Bluetooth::Unknown => ("Your Mac will ask in a moment.", GOLD),
        };
        let cards = [
            (
                "folder.fill",
                "Files",
                "The games, your saves and your Forge maps are in a folder on this Mac. If it asks whether Halo may use that folder, click Allow.",
                "Without it Halo cannot read the games.",
                SECONDARY,
            ),
            (
                "antenna.radiowaves.left.and.right",
                "Bluetooth",
                "Halo uses Bluetooth to find your controllers. When your Mac asks, click Allow. Halo won’t look for anything else.",
                state,
                color,
            ),
        ];
        for (i, (icon, title, text, state, color)) in cards.into_iter().enumerate() {
            let card = r(LEFT + i as f64 * 732., 284, 708, 330);
            panel(card, 14.);
            symbol(icon, r(card.x + 32., card.y + 32., 60, 52), AQUA);
            label(
                title,
                r(card.x + 116., card.y + 28., 560, 60),
                heading(42),
                TEXT,
            );
            let area = r(card.x + 34., card.y + 108., 640, 136);
            label(text, area, small(25).multi(), SECONDARY);
            let line = r(card.x + 34., card.y + 262., 640, 44);
            label(state, line, bright(26).min(22), color);
            self.describe(card, format!("{title}. {text} {state}."));
        }
        let asks = room.connecting.bluetooth == Bluetooth::Unknown;
        let main = r(
            if asks { 418. } else { 568. },
            664,
            if asks { 330. } else { 400. },
            72,
        );
        self.control("Go to the lobby", main, Zone::SetUp, None);
        if asks {
            let other = r(764, 664, 354, 72);
            self.control("Ask about Bluetooth", other, Zone::AskBluetooth, None);
        }
        let line = "No controller yet? Halo goes on by itself once your Mac has its answer.";
        let area = r(LEFT, 756, WIDE, 40);
        label(line, area, small(24).center(), SECONDARY);
        self.describe(area, line);
        self.hints(&[(Press::Yes, "Return", "Go on")]);
    }

    /// Everybody stands up, and sits down again in the order they press.
    pub(super) fn change_places(&mut self) {
        let room = self.room;
        let seated = room.seated_anew().unwrap_or_default();
        self.top(
            "Change places",
            "Everybody presses A or × on their own controller. The first is player 1.",
        );
        let count = room.party.seats.len();
        let screen = r(298, 176, 940, 529);
        for (i, &color) in SEATS.iter().enumerate().take(count) {
            let cell = split_cell(screen, count, i).inset(5.);
            let next = i == seated;
            let here = i < seated;
            fill(cell, INK.alpha(0.84), 12.);
            fill(cell, color.alpha(if here { 0.34 } else { 0.1 }), 12.);
            stroke(
                cell,
                color.alpha(if here || next { 1. } else { 0.4 }),
                12.,
                if next { 5. } else { 2. },
            );
            label(
                format!("P{}", i + 1),
                r(cell.x, cell.mid_y() - 62., cell.width, 72),
                heading(64).center(),
                color.light(),
            );
            let device = room.party.seats.get(i).filter(|s| here && s.online);
            let words = match device {
                Some(seat) => seat.device.short_name(),
                None if next => "Press A or ×".into(),
                None => split_place(count, i).unwrap_or_default().into(),
            };
            let area = r(cell.x + 12., cell.mid_y() + 14., cell.width - 24., 44);
            let ink = if next { GOLD } else { TEXT };
            label(&words, area, bright(29).center().min(22), ink);
            self.describe(cell, format!("Player {}. {words}.", i + 1));
        }
        let words = "Whoever presses nothing keeps their place.";
        label(words, r(LEFT, 730, WIDE, 40), small(25).center(), SECONDARY);
        self.hints(&[(Press::Back, "Esc", "Done")]);
    }

    /// Getting ready can take many minutes, and whoever has only a controller has to get out of it too.
    fn hold_to_quit(&mut self, desk: &Desk) {
        let Some(pad) = desk.early_pad() else { return };
        let held = desk.quit_fraction();
        let name = pad.cancel_name();
        let words = match held > 0. {
            true => format!("{name}  Keep holding to quit"),
            false => format!("{name}  Hold to quit"),
        };
        let area = r(568, 658, 400, 36);
        fill(r(area.x, area.max_y(), area.width * held, 5), GOLD, 0.);
        label(&words, area, small(24).center().min(22), SECONDARY);
        self.describe(area, words);
        if held > 0. {
            self.moves(r(area.x, area.y, area.width, 44));
        }
    }

    pub(super) fn preparing(mut self, desk: &Desk) -> Board {
        let (prepare, now) = (&desk.front.prepare, desk.now());
        self.background();
        self.image("logo", r(649, 120, 238, 62), true);
        let card = r(228, 226, 1080, 480);
        panel(card, 16.);
        let failed = matches!(prepare.stage(), Stage::Failed(_));
        label(
            prepare.title(),
            r(268, 254, 1000, 76),
            heading(58).center().min(40),
            if failed { ALERT } else { TEXT },
        );
        let detail = prepare.detail(now);
        label(
            &detail,
            r(288, 350, 960, 108),
            small(26).center().multi(),
            SECONDARY,
        );
        let progress = prepare.progress(now).unwrap_or_default();
        self.describe(card, format!("{}. {detail} {progress}", prepare.title()));
        if failed {
            let pad = desk.early_pad();
            let name =
                |usual: &'static str, of: fn(&crate::Device) -> &'static str| pad.map_or(usual, of);
            let again = name("A", |d| d.confirm_name());
            let quit = name("B", |d| d.cancel_name());
            let style = bright(30).center();
            // Halo has to be closed then: that is the only button.
            let refused = prepare.is_refused();
            if !refused {
                let gold = r(428, 540, 330, 76);
                fill(gold, GOLD, 9.);
                stroke(gold.inset(-5.), GOLD.alpha(0.55), 12., 1.5);
                self.board.gold = Some(Zone::TryAgain);
                label(format!("{again}  Try again"), gold, style, INK);
                self.zone(gold, Zone::TryAgain, "Try again");
            }
            let other = r(if refused { 603. } else { 778. }, 540, 330, 76);
            panel(other, 9.);
            let held = desk.quit_fraction();
            if held > 0. {
                fill(
                    r(other.x, other.y, other.width * held, 76),
                    GOLD.alpha(0.35),
                    0.,
                );
            }
            label(format!("{quit}  Hold to quit"), other, style, TEXT);
            self.zone(other, Zone::Quit, "Quit");
            return self.board;
        }
        let track = r(328, 520, 880, 14);
        fill(track, LINE, 0.);
        if let Some(fraction) = prepare.fraction() {
            fill(r(328, 520, 880. * fraction, 14), GOLD, 0.);
        } else {
            // Nobody can tell how long this takes.
            let phase = (1. + (now * 2.2).sin()) * 0.5;
            fill(r(328. + phase * 680., 520, 200, 14), GOLD, 0.);
        }
        label(&progress, r(268, 550, 1000, 46), heading(34).center(), GOLD);
        let after = "The menu opens by itself when this is done.";
        label(after, r(268, 616, 1000, 36), small(24).center(), MUTED);
        self.hold_to_quit(desk);
        if matches!(prepare.stage(), Stage::Building { .. }) {
            let tip = prepare.tip(now);
            let area = r(LEFT, 742, WIDE, 48);
            label(tip, area, bright(26).center().min(22), BLUE);
            self.describe(area, tip);
        } else {
            self.moves(track);
        }
        self.board
    }
}
