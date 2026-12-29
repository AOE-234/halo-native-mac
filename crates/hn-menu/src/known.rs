//! The controllers that were here before: which of them is connected, how full its battery is, and what to press on the
//! others. Pressing is the only way back. The app does not call a controller by itself: it could take one away from the
//! console or the Mac that it is used with now.
use crate::Charge;
use hn_input::{DeviceStatus, Kind, Transport, finding::Listed, pairing::Method};
use serde::{Deserialize, Serialize};

/// One that somebody has used in this app without a cable, for the kinds that macOS keeps no list of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remembered {
    pub id: String,
    /// [`Kind::name`].
    pub kind: String,
}
/// So many are kept, the ones used last.
const KEPT: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whereabouts {
    /// Somebody plays with it, 0 to 3.
    Player(usize),
    /// It is here, and nobody has pressed a button on it yet.
    Waiting,
    /// The Mac has it, and has not handed it on yet.
    OnTheMac,
    Away,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownPad {
    pub kind: Kind,
    pub name: String,
    pub place: Whereabouts,
    pub battery: Option<Charge>,
}

fn kind_named(name: &str) -> Option<Kind> {
    Kind::ALL.into_iter().find(|k| k.name() == name)
}

/// Notes who is here now. True when there is something new to keep.
pub(crate) fn remember(kept: &mut Vec<Remembered>, there: &[DeviceStatus]) -> bool {
    let before = kept.clone();
    for d in there {
        // A Joy-Con has one number, and a pair has both.
        let wireless = d.transport != Transport::Usb && d.presses > 0;
        for id in d.ids.iter().filter(|_| wireless && d.kind != Kind::Generic) {
            let kind = d.kind.name().to_owned();
            if kept.iter().any(|k| k.id == *id && k.kind == kind) {
                continue;
            }
            kept.retain(|k| k.id != *id);
            kept.push(Remembered {
                id: id.clone(),
                kind,
            });
        }
    }
    let over = kept.len().saturating_sub(KEPT);
    kept.drain(..over);
    *kept != before
}

/// All of them, each once: first who is here, then who is not.
pub(crate) fn known(
    there: &[DeviceStatus],
    listed: &[Listed],
    kept: &[Remembered],
) -> Vec<KnownPad> {
    let mut all: Vec<_> = there
        .iter()
        .map(|d| KnownPad {
            kind: d.kind,
            name: match d.kind {
                Kind::Generic if !d.name.is_empty() => d.name.clone(),
                kind => kind.name().into(),
            },
            place: d.player.map_or(Whereabouts::Waiting, Whereabouts::Player),
            battery: d.battery.map(|b| Charge {
                percent: (b.level * 100.).round().clamp(0., 100.) as u8,
                charging: b.charging,
            }),
        })
        .collect();
    all.sort_by_key(|p| match p.place {
        Whereabouts::Player(n) => n,
        _ => usize::MAX,
    });
    let here = |l: &Listed| {
        let own = there.iter().any(|d| d.ids.iter().any(|id| l.spot.is(id)));
        // Apple's framework tells no address, so for those that are connected the kind has to do.
        own || l.connected
            && there
                .iter()
                .any(|d| Method::of(d.kind) == Method::of(l.kind))
    };
    all.extend(listed.iter().filter(|l| !here(l)).map(|l| KnownPad {
        kind: l.kind,
        name: match l.kind {
            Kind::Generic => l.name.clone(),
            kind => kind.name().into(),
        },
        place: match l.connected {
            true => Whereabouts::OnTheMac,
            false => Whereabouts::Away,
        },
        battery: None,
    }));
    let mut pairs = vec![];
    for k in kept {
        let Some(kind) = kind_named(&k.kind) else {
            continue;
        };
        let here = there.iter().any(|d| {
            d.ids.contains(&k.id) || d.ids.is_empty() && Method::of(d.kind) == Method::of(kind)
        });
        // The Mac's own list is the better one, for the kinds that are in it.
        let told = listed
            .iter()
            .any(|l| Method::of(l.kind) == Method::of(kind));
        // Both halves of a pair have been noted under the pair's name.
        let pair = matches!(kind, Kind::JoyCons | Kind::JoyCons2);
        if here || told || pair && pairs.contains(&kind) {
            continue;
        }
        if pair {
            pairs.push(kind)
        }
        all.push(KnownPad {
            kind,
            name: kind.name().into(),
            place: Whereabouts::Away,
            battery: None,
        });
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_input::finding::Spot;

    fn device(kind: Kind, ids: &[&str], player: Option<usize>) -> DeviceStatus {
        DeviceStatus {
            kind,
            name: kind.name().into(),
            ids: ids.iter().map(|i| i.to_string()).collect(),
            player,
            presses: 1,
            battery: Some(hn_input::Battery {
                level: 0.42,
                charging: false,
            }),
            ..DeviceStatus::made_up()
        }
    }
    fn listed(address: &str, kind: Kind, connected: bool) -> Listed {
        Listed {
            spot: Spot::of_address(address).unwrap(),
            name: kind.name().into(),
            kind,
            connected,
        }
    }

    #[test]
    fn everybody_is_there_once() {
        let there = [
            device(Kind::Switch2Pro, &["aa"], None),
            device(Kind::DualSense, &["GamePad-1"], Some(1)),
            device(Kind::JoyCons, &["0cee99000102", "0cee99000103"], Some(0)),
        ];
        let list = [
            listed("0c-ee-99-00-01-02", Kind::JoyConLeft, true),
            listed("0c-ee-99-00-01-03", Kind::JoyConRight, true),
            listed("0c-ee-99-00-01-04", Kind::DualSense, true),
            listed("0c-ee-99-00-01-05", Kind::DualSense, false),
            listed("0c-ee-99-00-01-06", Kind::SwitchPro, true),
        ];
        let kept = ["aa", "bb"].map(|id| Remembered {
            id: id.into(),
            kind: Kind::Switch2Pro.name().into(),
        });
        let all = known(&there, &list, &kept);
        let short: Vec<_> = all.iter().map(|p| (p.kind, p.place)).collect();
        use Whereabouts::*;
        assert_eq!(
            short,
            [
                (Kind::JoyCons, Player(0)),
                (Kind::DualSense, Player(1)),
                (Kind::Switch2Pro, Waiting),
                (Kind::DualSense, Away),
                (Kind::SwitchPro, OnTheMac),
                (Kind::Switch2Pro, Away),
            ]
        );
        assert_eq!(all[0].battery.unwrap().percent, 42);
        assert!(known(&[], &[], &[]).is_empty());
    }

    #[test]
    fn those_without_a_cable_are_remembered_for_the_next_evening() {
        let mut kept = vec![];
        let mut pad = device(Kind::Switch2Pro, &["aa"], Some(0));
        pad.presses = 0;
        assert!(!remember(&mut kept, std::slice::from_ref(&pad)));
        pad.presses = 3;
        assert!(remember(&mut kept, std::slice::from_ref(&pad)));
        assert!(!remember(&mut kept, std::slice::from_ref(&pad)));
        assert_eq!(known(&[], &[], &kept)[0].kind, Kind::Switch2Pro);
        pad.transport = Transport::Usb;
        pad.ids = vec!["cable".into()];
        assert!(!remember(&mut kept, std::slice::from_ref(&pad)));
        // Two halves are one line, and a long list lets go of the oldest.
        let pair = device(Kind::JoyCons2, &["l", "r"], Some(0));
        remember(&mut kept, &[pair]);
        assert_eq!(known(&[], &[], &kept).len(), 2);
        for n in 0..40 {
            remember(&mut kept, &[device(Kind::Xbox, &[&n.to_string()], None)]);
        }
        assert_eq!((kept.len(), &*kept[15].id), (16, "39"));
    }
}
