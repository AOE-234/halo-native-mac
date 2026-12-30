//! Still images only. Neither the window nor the live lobby calls this module.
use super::{
    Board, Rect,
    draw::{r, split_cell},
    native::*,
};
use crate::{MatchField, MatchPlan, Party};
use hn_input::{Control, Kind};

pub fn picture(
    art: &Artwork,
    p: &MatchPlan,
    players: &Party,
    choosing: bool,
) -> Result<(), String> {
    for key in [
        "backdrop".into(),
        "logo".into(),
        "difficulty-2".into(),
        map_art(p),
    ]
    .into_iter()
    .chain(p.data.games.iter().map(|g| format!("cover-{}", g.id)))
    .chain(p.game().modes.iter().map(|m| format!("mode-{}", m.id)))
    {
        if art.image(&key).is_none() {
            return Err(format!("Missing {key}"));
        }
    }
    let board = art.frame(3840., 2160., |art, scale| {
        let frame = scale.frame;
        fill(frame, INK, 0.);
        art.paint_image("backdrop", frame, false, 1., 0.5);
        gradient(frame, INK.alpha(0.26), INK.alpha(0.78));
        header(art, p, 212.);
        selection(art, p);
        roster(players);
        footer(players);
        if choosing {
            modes(art, p, frame);
        }
        Board::default()
    });
    if !board.cut.is_empty() || board.smallest < SMALLEST {
        return Err(format!("Type check: {board:?}"));
    }
    Ok(())
}
fn map_art(p: &MatchPlan) -> String {
    format!(
        "{}-{}",
        if p.mode().is_coop() {
            "loading"
        } else {
            "wide"
        },
        p.key()
    )
}

use super::lobby::header;
fn section(title: &str, x: f64, w: f64) {
    let style = bright(22).spaced(2.4);
    let width = label(title, r(x, 377, w, 34), style, BLUE).ceil();
    line(x + width + 18., 394., w - width - 18.);
}
fn selection(art: &Artwork, p: &MatchPlan) {
    let campaign = p.mode().is_coop();
    section("MODE", 48., 404.);
    section(if campaign { "MISSION" } else { "MAP" }, 476., 532.);
    let mode = r(48, 424, 404, 344);
    {
        let _mask = clip(mode, 16.);
        gradient(mode, rgb(0x1d4262).alpha(0.66), rgb(0x0d2035).alpha(0.78));
        gradient_across(mode, rgb(0x437daf).alpha(0.10), INK.alpha(0.08));
        art.paint_image(
            &format!("mode-{}", p.mode().id),
            r(76, 454, 96, 96),
            true,
            1.,
            0.5,
        );
        symbol("chevron.right", r(396, 452, 30, 32), BLUE);
        let word = if campaign { "Campaign" } else { &p.mode().name };
        label(word, r(74, 563, 358, 110), heading(119).min(68), TEXT);
        if campaign {
            art.paint_image("difficulty-2", r(78, 695, 39, 40), true, 1., 0.5);
            label(
                format!("{}  ·  Co-op", p.value(MatchField::Difficulty)),
                r(130, 694, 300, 50),
                bright(30),
                BLUE,
            );
        } else {
            label(
                "Free for all  ·  25 points",
                r(80, 695, 354, 50),
                bright(28),
                BLUE,
            );
        }
    }
    stroke(mode, LINE, 16., 1.);
    let map = r(476, 424, 532, 344);
    {
        let _mask = clip(map, 16.);
        art.paint_image(&map_art(p), map, false, 1., 0.5);
        gradient(r(476, 580, 532, 188), INK.alpha(0.), INK.alpha(0.94));
        label(
            &p.level().name,
            r(502, 664, 486, 92),
            heading(63).min(44),
            TEXT,
        );
        dot(967., 468., 46., INK.alpha(0.52));
        symbol("chevron.right", r(953, 452, 30, 32), TEXT);
    }
    stroke(map, LINE, 16., 1.);
}

fn roster(players: &Party) {
    let n = players.connected();
    section("PLAYERS", 1032., 376.);
    label(
        format!("{n} / 4"),
        r(1412, 378, 76, 36),
        bright(24).right(),
        SECONDARY,
    );
    if n == 0 {
        let area = r(1032, 424, 456, 344);
        fill(area, INK.alpha(0.45), 16.);
        stroke(area, LINE, 16., 1.);
        symbol("gamecontroller", r(1060, 448, 52, 48), GOLD);
        label("How to join", r(1128, 442, 342, 60), heading(40), GOLD);
        line(1058., 518., 404.);
        for (i, (name, key, face)) in [
            ("Xbox", "☰", "A"),
            ("PlayStation", "Options", "✕"),
            ("Switch", "+", "A"),
        ]
        .iter()
        .enumerate()
        {
            let cy = 568. + 72. * i as f64;
            label(name, r(1060, cy - 20., 188, 48), bright(28), TEXT);
            let cap = r(1346. - sign_width(key), cy - 19., sign_width(key), 38);
            if i == 0 {
                dot(1326., cy, 38., rgb(0x274765));
                symbol("line.3.horizontal", r(1312, cy - 14., 28, 28), TEXT);
            } else {
                button_sign(key, cap.x, cy, None);
            }
            label(
                "or",
                r(1354, cy - 20., 50, 40),
                small(22).center(),
                SECONDARY,
            );
            button_sign(face, 1416., cy, None);
        }
        return;
    }
    for (i, color) in SEATS.iter().enumerate() {
        let y = 424. + 88. * i as f64;
        let slot = r(1032, y, 456, 80);
        let cy = slot.mid_y();
        let Some(seat) = players.seats.get(i) else {
            fill(slot, INK.alpha(0.35), 10.);
            stroke(slot, LINE.alpha(0.14), 10., 1.);
            label(
                format!("P{}", i + 1),
                r(1054, y, 74, 80),
                heading(37),
                MUTED,
            );
            symbol("plus", r(1407, cy - 13., 26, 26), MUTED);
            continue;
        };
        let c = color.light();
        let kind = seat.device.kind.unwrap_or_default();
        let held = seat.suppressed & seat.device.pad.buttons & crate::Control::SOUTH != 0;
        {
            let _mask = clip(slot, 10.);
            fill(slot, INK.alpha(0.78), 0.);
            gradient_across(slot, color.alpha(0.34), color.alpha(0.08));
            fill(r(1032, y, 5, 80), c, 0.);
        }
        stroke(slot, c.alpha(0.45), 10., 1.);
        label(format!("P{}", i + 1), r(1054, y, 74, 80), heading(42), c);
        let tv = r(1123, cy - 16., 52, 32);
        stroke(tv, c, 0., 1.5);
        fill(split_cell(tv, n, i).inset(3.), c, 0.);
        let device = kind
            .name()
            .trim_end_matches(" Controller")
            .trim_end_matches(" controller");
        label(
            device,
            r(
                1198,
                if held { y + 5. } else { y + 3. },
                164,
                if held { 40 } else { 80 },
            ),
            bright(29).min(24),
            TEXT,
        );
        if held {
            label("Let go of A", r(1198, y + 41., 170, 32), bright(23), GOLD);
        }
        diamond(kind, seat.device.pad.buttons, 1420., cy);
    }
}
fn diamond(kind: Kind, bits: u16, x: f64, y: f64) {
    use Control::*;
    let palette = match kind {
        Kind::Xbox => [0x86f68b, 0xff7867, 0x83caff, 0xffd360],
        Kind::DualSense => [0x9fcfff, 0xff8b89, 0xffa9dd, 0x75e6cd],
        _ => [0xd9eaff; 4],
    };
    for ((key, dx, dy), ink) in [
        (South, 0., 19.),
        (East, 28., 0.),
        (West, -28., 0.),
        (North, 0., -19.),
    ]
    .into_iter()
    .zip(palette)
    {
        let down = key.bit().is_some_and(|b| bits & b != 0);
        let (x, y, c) = (x + dx, y + dy, rgb(ink));
        if down {
            for i in 0..11 {
                dot(x, y, 32. + i as f64 * 2., c.alpha(0.085));
            }
            dot(x, y, 31., TEXT);
            dot(x, y, 27., c);
        } else {
            dot(x, y, 28., INK.alpha(0.94));
            circle(r(x - 13.5, y - 13.5, 27, 27), c.alpha(0.77), 1.5);
        }
        let ink = if down { INK } else { c };
        if kind == Kind::DualSense {
            match key {
                East => circle(r(x - 7., y - 7., 14, 14), ink, 2.4),
                West => stroke(r(x - 7., y - 7., 14, 14), ink, 0., 2.3),
                North => symbol("triangle", r(x - 10., y - 10., 20, 20), ink),
                _ => symbol("xmark", r(x - 9., y - 9., 18, 18), ink),
            }
        } else if let Some(key) = kind.glyph(key) {
            label(
                key.label,
                r(x - 15., y - 13.5, 30, 30),
                bright(22).center(),
                ink,
            );
        }
    }
}
pub(super) fn footer(players: &Party) {
    line(48., 788., 1440.);
    let none = players.connected() == 0;
    if !none {
        for (x, key) in [(48, "LB"), (106, "RB")] {
            let cap = r(x, 815, 50, 34);
            fill(cap, INK, 6.);
            stroke(cap, SECONDARY, 6., 1.5);
            label(key, r(x, 817, 50, 34), bright(22).center(), TEXT);
        }
        label("Game", r(170, 809, 112, 52), bright(27), TEXT);
        for (x, key, title, c) in [
            (296, "X", "Surprise me", rgb(0x85caff)),
            (545, "Y", "My player", GOLD),
        ] {
            dot(x as f64 + 18., 832., 36., INK);
            circle(r(x, 814, 36, 36), c, 1.5);
            label(key, r(x, 816, 36, 36), bright(25).center(), c);
            label(title, r(x + 50, 809, 192, 52), bright(27), TEXT);
        }
        let more = r(784, 802, 224, 64);
        fill(more, TILE, 10.);
        stroke(more, LINE, 10., 1.);
        symbol("ellipsis", r(832, 819, 34, 30), BLUE);
        label("More", r(880, 809, 114, 50), heading(35), TEXT);
        let play = r(1032, 802, 456, 64);
        fill(play, GOLD, 12.);
        dot(1188., 834., 38., INK);
        symbol("line.3.horizontal", r(1174, 820, 28, 28), GOLD);
        label("PLAY", r(1228, 806, 190, 64), bright(38).spaced(1.6), INK);
    } else {
        symbol("power", r(439, 813, 42, 42), GOLD);
        label(
            "Turn on a controller",
            r(495, 805, 354, 58),
            heading(36),
            TEXT,
        );
        label("or", r(820, 805, 68, 58), heading(32).center(), SECONDARY);
        symbol("cable.connector", r(907, 813, 42, 42), GOLD);
        label("plug one in", r(957, 805, 236, 58), heading(36), TEXT);
    }
}
fn modes(art: &Artwork, p: &MatchPlan, frame: Rect) {
    fill(frame, INK.alpha(0.70), 0.);
    let panel = r(100, 114, 1336, 672);
    fill(panel, rgb(0x0b2035), 20.);
    stroke(panel, BLUE.alpha(0.48), 20., 1.);
    label("Choose a mode", r(144, 140, 720, 66), heading(52), TEXT);
    for (x, button, action, c) in [
        (1070, "A", "Select", rgb(0x86f68b)),
        (1250, "B", "Back", rgb(0xff8a80)),
    ] {
        circle(r(x, 155, 36, 36), c, 1.5);
        label(button, r(x, 157, 36, 36), bright(25).center(), c);
        label(action, r(x + 50, 146, 120, 60), bright(27), TEXT);
    }
    for (i, m) in p.game().modes.iter().enumerate() {
        let x = 144. + 316. * (i % 4) as f64;
        let y = 232. + 128. * (i / 4) as f64;
        let tile = r(x, y, 300, 112);
        let on = i == p.mode_id;
        fill(tile, if on { GOLD } else { rgb(0x163451) }, 12.);
        stroke(tile, LINE, 12., 1.);
        let icon = r(x + 20., y + 25., 62, 62);
        if on {
            dot(icon.mid_x(), icon.mid_y(), 72., INK);
        }
        art.paint_image(&format!("mode-{}", m.id), icon, true, 1., 0.5);
        let name = m.name.trim_end_matches(" Co-op");
        label(
            name,
            r(x + 102., y, 186, 112),
            heading(30).min(22),
            if on { INK } else { TEXT },
        );
    }
}
