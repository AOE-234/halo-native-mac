//! Letters for a name, by controller, as in Smash Native. It lies over the lobby.
use super::{draw::*, native::*};
use crate::{Device, Key, LETTERS, Layer, Zone};
use hn_input::{Kind, words};
use hn_voice::{State, Why};

impl Canvas<'_> {
    pub(super) fn keyboard(&mut self) {
        let room = self.room;
        let Some(typing) = &room.typing else { return };
        let device = room.party.seats.get(typing.seat).map(|s| &s.device);
        let color = SEATS[typing.seat.min(3)];
        let (unit, step, gap, edge) = (80., 72., 8., 32.);
        let wide = 13. * unit - gap + 2. * edge;
        let level = match typing.speech {
            State::Listening { level } => Some(f64::from(level)),
            _ => None,
        };
        let reason = match typing.speech {
            State::Asking => Some(words::ASK),
            State::Cannot(why) => Some(match why {
                Why::Microphone => words::NO_MIC_ACCESS,
                Why::Speech => words::NO_SPEECH,
                Why::NoMicrophone => words::NO_MIC,
                Why::NotOnThisMac => words::LOCAL_ONLY,
                Why::Broken => words::BROKEN,
            }),
            _ => None,
        };
        let extra = if reason.is_some() || !typing.choices.is_empty() {
            72.
        } else {
            0.
        };
        let ground = r(768. - wide / 2., 170. - extra * 0.5, wide, 560. + extra);
        fill(ground, rgb(0x0a2036).alpha(0.98), 22.);
        stroke(ground, color, 22., 3.);
        let x = ground.x + edge;
        label(
            format!("P{}", typing.seat + 1),
            r(x, ground.y + 40., 108, 96),
            heading(60).center(),
            color.light(),
        );

        // One place for each letter: how long a name may be is seen.
        let (first, box_) = (x + 136., 104.);
        let place = |n: usize| r(first + n as f64 * (box_ + 8.), ground.y + 40., box_, 96);
        for n in 0..LETTERS {
            let area = place(n);
            let letter = typing.text.get(n).filter(|l| **l != ' ');
            if let Some(letter) = letter {
                label(letter.to_string(), area, heading(84).center(), TEXT);
            }
            let there = n < typing.text.len();
            let under = if let Some(level) = level {
                color.light().alpha(0.55 + 0.45 * level)
            } else if there {
                color.light()
            } else {
                LINE
            };
            let weight = 4. + level.unwrap_or(0.) * 7.;
            fill(
                r(area.x, area.max_y() + 4. - weight, box_, weight),
                under,
                0.,
            );
        }
        // Where the next letter goes: in the empty place, or before the letter that is there.
        let at = typing.at;
        let mark = match at < typing.text.len() || at == LETTERS {
            true => place(at.min(LETTERS)).x - 6.,
            false => place(at).mid_x() - 2.,
        };
        fill(r(mark, ground.y + 52., 4, 72), GOLD, 0.);
        self.describe(
            r(first, ground.y + 40., 8. * (box_ + 8.), 100),
            format!("Player {} name: {}.", typing.seat + 1, typing.text()),
        );

        let top = ground.y + 176.;
        let kind = device.map_or(Kind::Xbox, Device::kind);
        if let Some(reason) = reason {
            let mut area = r(x, top + 5. * step, wide - edge * 2., 58);
            if matches!(typing.speech, State::Asking) {
                let start =
                    area.mid_x() - (text_width(reason, bright(27)) + 72.).min(area.width) * 0.5;
                mac_click(r(start, area.y + 2., 60, 54));
                area.x += 72.;
                area.width -= 72.;
            }
            label(
                reason,
                area,
                bright(27).center().min(22),
                if typing.active() { TEXT } else { SECONDARY },
            );
            self.describe(area, reason);
        }
        for key in typing.keys() {
            let mut rect = r(
                x + key.x * unit,
                top + key.row as f64 * step,
                key.width * unit - gap,
                step - gap,
            );
            if key.key == Key::Microphone
                && let Some(since) = typing.shake
            {
                let t = ((room.now - since) / 0.32).clamp(0., 1.);
                rect.x += 6. * (1. - t) * (6. * std::f64::consts::PI * t).sin();
            }
            let zone = Zone::Key(key.key);
            let hot = self.is_hot(zone);
            let on = matches!(
                (key.key, typing.layer),
                (Key::Shift, Layer::Capitals) | (Key::Signs, Layer::Signs)
            );
            let base = if on { rgb(0x2c5a80) } else { rgb(0x16344f) };
            fill(rect, if hot { GOLD } else { base }, 8.);
            if hot {
                self.board.gold = Some(zone);
                stroke(rect.inset(-4.), GOLD.alpha(0.55), 10., 1.5);
            } else if self.is_near(zone) {
                stroke(rect, AQUA, 8., 2.)
            }
            let ink = if hot { INK } else { TEXT };
            // What stands on the key, and the button in hand that does the same.
            let (word, picture, spoken, press) = match key.key {
                Key::Letter(letter) => {
                    let letter = letter.to_string();
                    label(&letter, rect, heading(38).center(), ink);
                    self.zone(rect, zone, letter);
                    continue;
                }
                Key::Choice(index) => {
                    let word = &typing.choices[index];
                    if hot {
                        symbol(
                            "checkmark",
                            r(rect.x + 24., rect.mid_y() - 13., 27, 26),
                            ink,
                        );
                    }
                    label(
                        word,
                        rect.inset_by(45., 0.),
                        heading(38).center().min(24),
                        ink,
                    );
                    self.zone(rect, zone, word.as_str());
                    continue;
                }
                Key::Microphone => {
                    let dim = matches!(typing.speech, State::Cannot(_));
                    let ink = if dim {
                        fill(rect, INK.alpha(0.9), 8.);
                        if hot {
                            stroke(rect, GOLD, 8., 2.);
                        }
                        SECONDARY
                    } else {
                        ink
                    };
                    if typing.active() {
                        fill(rect, INK, 8.);
                        fill(rect, color.alpha(0.32), 8.);
                        stroke(
                            rect.inset(-2.),
                            color.light(),
                            9.,
                            2. + 3. * level.unwrap_or(0.),
                        );
                    }
                    let sign = device.and_then(|d| d.printed(hn_input::Control::RightStick));
                    let active = typing.active();
                    let width = sign.map_or(0., |key| sign_width(key) + 14.);
                    let wave = if level.is_some() { 84. } else { 34. };
                    let mut start = rect.mid_x() - (width + wave) * 0.5;
                    if let Some(key) = sign {
                        button_sign(key, start, rect.mid_y(), None);
                        start += width;
                    }
                    if let Some(level) = level {
                        for (i, a) in [0.25, 0.5, 0.83, 0.39, 1., 0.65, 0.42, 0.2]
                            .into_iter()
                            .enumerate()
                        {
                            let h = 6. + a * level * 37.;
                            fill(
                                r(start + 10.5 * i as f64, rect.mid_y() - h * 0.5, 6, h),
                                color.light(),
                                3.,
                            );
                        }
                    } else {
                        let icon = match typing.speech {
                            State::Opening | State::Thinking | State::Asking => "ellipsis",
                            State::Cannot(_) => "mic.slash.fill",
                            _ => "mic.fill",
                        };
                        symbol(
                            icon,
                            r(start, rect.mid_y() - 18., 34, 36),
                            if active { TEXT } else { ink },
                        );
                    }
                    self.zone(
                        rect,
                        zone,
                        if level.is_some() {
                            "Listening. Say a name."
                        } else {
                            "Voice typing."
                        },
                    );
                    continue;
                }
                Key::Space => ("Space", "", "Space", Some(Press::North)),
                Key::Delete => ("", "delete.left", "Delete", Some(Press::Back)),
                Key::Left => ("", "chevron.left", "Move left", None),
                Key::Right => ("", "chevron.right", "Move right", None),
                Key::Shift => ("", "shift", "Shift", Some(Press::West)),
                Key::Signs => ("#+=", "", "Symbols", None),
                Key::Cancel => ("Cancel", "", "Cancel", None),
                Key::Done => ("Done", "", "Done", None),
            };
            let style = bright(28);
            let own = if picture.is_empty() {
                text_width(word, style)
            } else {
                36.
            };
            let sign = press
                .filter(|_| !room.keys)
                .map(|press| self.sign_of(press, ""))
                .filter(|(name, _)| name != "?");
            let done = key.key == Key::Done && !room.keys;
            let beside = match &sign {
                _ if done => 38. + 12.,
                Some((name, _)) => sign_width(name) + 12.,
                None => 0.,
            };
            let mut at = rect.mid_x() - (own + beside) / 2.;
            if done {
                let (ground, sign) = if hot { (INK, GOLD) } else { (TEXT, INK) };
                dot(at + 19., rect.mid_y(), 38., ground);
                symbol(
                    if matches!(
                        kind.family(),
                        hn_input::Family::Switch | hn_input::Family::Switch2
                    ) {
                        "plus"
                    } else {
                        "line.3.horizontal"
                    },
                    r(at + 6., rect.mid_y() - 13., 26, 26),
                    sign,
                );
            } else if let Some((name, face)) = sign {
                button_sign(&name, at, rect.mid_y(), face);
            }
            at += beside;
            if picture.is_empty() {
                label(word, r(at, rect.y + 3., own + 8., rect.height), style, ink);
            } else {
                symbol(picture, r(at, rect.mid_y() - 16., 36, 32), ink);
            }
            self.zone(rect, zone, spoken);
        }
    }
}
