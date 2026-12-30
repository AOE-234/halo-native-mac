use hn_input::{DeviceStatus, Kind, Transport};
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

#[cfg(test)]
mod tests {
    use super::*;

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
    #[test]
    fn those_without_a_cable_are_remembered_for_the_next_evening() {
        let mut kept = vec![];
        let mut pad = device(Kind::Switch2Pro, &["aa"], Some(0));
        pad.presses = 0;
        assert!(!remember(&mut kept, std::slice::from_ref(&pad)));
        pad.presses = 3;
        assert!(remember(&mut kept, std::slice::from_ref(&pad)));
        assert!(!remember(&mut kept, std::slice::from_ref(&pad)));
        assert_eq!(kept[0].kind, Kind::Switch2Pro.name());
        pad.transport = Transport::Usb;
        pad.ids = vec!["cable".into()];
        assert!(!remember(&mut kept, std::slice::from_ref(&pad)));
        // Each half retains its ID, and a long list lets go of the oldest.
        let pair = device(Kind::JoyCons2, &["l", "r"], Some(0));
        remember(&mut kept, &[pair]);
        assert_eq!(kept.len(), 3);
        for n in 0..40 {
            remember(&mut kept, &[device(Kind::Xbox, &[&n.to_string()], None)]);
        }
        assert_eq!((kept.len(), &*kept[15].id), (16, "39"));
    }
}
