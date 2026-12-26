//! Extra version-70 methods. One private inbox per host, no transport.
//! Install on the new host before handing it to CreateGameEngine's object.
use hn_abi::{HostError, HostFunction, HostResult, ImageLoader, host_fn, loud_stop};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
};

const LOCAL: u64 = 0x0009_0000_0000_0100;
const MACHINE: u64 = 0x434f_5543_4800_0001;
fn mapping() -> [u8; 66] {
    let mut m = [255; 66];
    m[..11].copy_from_slice(&[12, 5, 11, 11, 15, 13, 2, 0, 1, 8, 9]);
    for (i, v) in [
        (13, 15),
        (15, 13),
        (20, 7),
        (21, 12),
        (22, 12),
        (24, 0),
        (49, 0),
        (55, 11),
        (56, 4),
        (58, 15),
        (62, 12),
        (63, 10),
        (64, 14),
        (65, 5),
    ] {
        m[i] = v;
    }
    m
}
struct Match {
    seats: usize,
    maps: u64,
    roster: Option<i32>,
    queue: VecDeque<(u32, Vec<u8>)>,
}
static MATCHES: Mutex<BTreeMap<u64, Match>> = Mutex::new(BTreeMap::new());
fn with<T>(this: u64, f: impl FnOnce(&mut Match) -> T) -> T {
    let mut all = MATCHES.lock().unwrap_or_else(|e| e.into_inner());
    f(all
        .get_mut(&this)
        .unwrap_or_else(|| loud_stop("Halo 2 callback outside match")))
}
host_fn! {
    fn roster(this: u64, list: *const u8) {
        if !list.is_null() {
            with(this, |m| {
                m.roster = Some(unsafe { list.add(0x210).cast::<i32>().read_unaligned() })
            });
        }
    }
}
host_fn! {
    fn submit(this: u64, peer: u64, p: *const u8, len: u32, ch: u32) -> i32 {
        if peer != MACHINE || p.is_null() || !(1..=65536).contains(&len) {
            return -3;
        }
        with(this, |m| {
            if m.queue.len() >= 256 {
                return -2;
            }
            let data = unsafe { std::slice::from_raw_parts(p, len as usize) }.to_vec();
            m.queue.push_back((ch, data));
            len as i32
        })
    }
}
host_fn! {
    fn receive(this: u64, p: *mut u8, cap: u32, peer: *mut u64, ch: u32) -> i32 {
        if p.is_null() || peer.is_null() || cap == 0 {
            return 0;
        }
        with(this, |m| {
            let Some(i) = m.queue.iter().position(|x| x.0 == ch) else {
                return 0;
            };
            let (_, data) = m.queue.remove(i).unwrap();
            let n = data.len().min(cap as usize);
            unsafe {
                p.copy_from_nonoverlapping(data.as_ptr(), n);
                peer.write_unaligned(MACHINE)
            }
            n as i32
        })
    }
}
fn prefix(b: &mut [u8]) -> bool {
    let Some(n) = b.iter().position(|&v| v == 0) else {
        return false;
    };
    if n == 0
        || n + 4 > b.len()
        || b[..n].contains(&b':')
        || b[..n]
            .split(|c| matches!(c, b'/' | b'\\'))
            .any(|part| part.is_empty() || part == b"..")
    {
        return false;
    }
    b.copy_within(0..=n, 3);
    b[..3].copy_from_slice(b"G:\\");
    true
}
host_fn! {
    fn asset(_this: u64, _kind: i32, p: *mut u8, cap: u32) -> u8 {
        if p.is_null() || !(2..=4096).contains(&cap) {
            return 0;
        }
        prefix(unsafe { std::slice::from_raw_parts_mut(p, cap as usize) }) as u8
    }
}
host_fn! {
    fn gamepad(this: u64, id: u64) -> u64 {
        with(this, |m| {
            let i = id.wrapping_sub(LOCAL) as usize;
            m.maps + if i < m.seats { 66 * i as u64 } else { 0 }
        })
    }
}
/// The names in the rule files are keys. These are the words for them in the collection's own `EN_Halo2.bin`.
const RULES: [(&str, &str); 40] = [
    ("$slayer", "Slayer"),
    ("$team_slayer", "Team Slayer"),
    ("$rockets", "Rockets"),
    ("$swords", "Swords"),
    ("$snipers", "Snipers"),
    ("$phantoms", "Phantoms"),
    ("$team_phantoms", "Team Phantoms"),
    ("$elimination", "Elimination"),
    ("$multi_flag_ctf", "Multi Flag CTF"),
    ("$ctf_classic", "CTF Classic"),
    ("$1_flag_ctf", "1 Flag CTF"),
    ("$1_flag_ctf_fast", "1 Flag CTF Fast"),
    ("$king", "King"),
    ("$team_king", "Team King"),
    ("$phantom_king", "Phantom King"),
    ("$crazy_king", "Crazy King"),
    ("$team_crazy_king", "Team Crazy King"),
    ("$oddball", "Oddball"),
    ("$rocketball", "Rocketball"),
    ("$swordball", "Swordball"),
    ("$team_ball", "Team Ball"),
    ("$low_ball", "Low Ball"),
    ("$fiesta", "Fiesta"),
    ("$2_on_1", "2 on 1"),
    ("$3_on_1", "3 on 1"),
    ("$ninjanaut", "Ninjanaut"),
    ("$phantom_fodder", "Phantom Fodder"),
    ("$dreadnaut", "Dreadnaut"),
    ("$multi_bomb", "Multi Bomb"),
    ("$single_bomb", "Single Bomb"),
    ("$single_bomb_fast", "Single Bomb Fast"),
    ("$neutral_bomb", "Neutral Bomb"),
    ("$blast_resort", "Blast Resort"),
    ("$3_plots", "3 Plots"),
    ("$land_grab", "Land Grab"),
    ("$gold_rush", "Gold Rush"),
    ("$control_issues", "Control Issues"),
    ("$contention", "Contention"),
    ("$phantom_elimination", "Phantom Elimination"),
    ("$swat", "SWAT"),
];
host_fn! {
    /// The words for a key. The scores on the screen ask with the name of the rules (halo2.dll +68d13e). The room is in
    /// letters. A key without words gets 0, as in today's app, and the engine then shows a name as it is in the file:
    /// right for the many rule files that have a plain name.
    fn words(_this: u64, key: *const u8, out: *mut u16, room: u32) -> u8 {
        if key.is_null() || out.is_null() {
            return 0;
        }
        let is = |want: &str| {
            // SAFETY: a text of the engine; `all` stops at its end at the latest.
            let mut at = want.bytes().chain([0]).enumerate();
            at.all(|(i, b)| unsafe { key.add(i).read() } == b)
        };
        let Some((_, words)) = RULES.iter().find(|(name, _)| is(name)) else {
            return 0;
        };
        if words.len() >= room as usize {
            return 0;
        }
        for (i, b) in words.bytes().chain([0]).enumerate() {
            // SAFETY: the engine gave the room.
            unsafe { out.add(i).write_unaligned(b.into()) };
        }
        1
    }
}
pub const EXTRA: [(usize, hn_abi::GuestFn); 7] = [
    (30, roster),
    (41, submit),
    (42, submit),
    (43, receive),
    (48, asset),
    (54, words),
    (116, gamepad),
];
/// # Safety
/// Caller owns this host's table and the game memory at maps for the entire
/// match. Detach only once every engine thread has left.
pub unsafe fn install(
    this: u64,
    table: &mut [u64],
    maps: *mut [[u8; 66]; 4],
    seats: usize,
    images: &dyn ImageLoader,
) -> HostResult<()> {
    if this == 0 || maps.is_null() || !(1..=4).contains(&seats) || table.len() < 117 {
        return Err(HostError("invalid Halo 2 callback storage".into()));
    }
    let mut all = MATCHES.lock().unwrap_or_else(|e| e.into_inner());
    if all.contains_key(&this) {
        return Err(HostError("host already installed".into()));
    }
    unsafe { maps.write([mapping(); 4]) };
    for (slot, call) in EXTRA {
        table[slot] = images.address_of(&HostFunction {
            dll: "halo2-host",
            name: match slot {
                30 => "roster",
                41 | 42 => "submit",
                43 => "receive",
                48 => "asset",
                54 => "words",
                _ => "gamepad",
            },
            call,
            finished: true,
        });
    }
    all.insert(
        this,
        Match {
            seats,
            maps: maps as u64,
            roster: None,
            queue: VecDeque::new(),
        },
    );
    Ok(())
}
pub(crate) fn roster_count(host: u64) -> Option<i32> {
    MATCHES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&host)?
        .roster
}
pub fn detach(this: u64) {
    MATCHES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&this);
}
#[test]
fn paths() {
    let mut p = *b"halo2\\x\0...";
    assert!(prefix(&mut p));
    assert_eq!(&p, b"G:\\halo2\\x\0");
    let mut traversal = *b"..\\x\0...";
    assert!(!prefix(&mut traversal));
    assert_eq!(mapping()[49], 0);
    assert_eq!(mapping()[12], 255);
}

#[test]
fn local_packets() {
    use hn_abi::{GuestCtx, call_guest};
    let mut stack = [0u64; 64];
    let mut ctx = GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(64) as u64;
    let mut maps = [[0u8; 66]; 4];
    let mut table = [0u64; 256];
    let id = 93;
    unsafe {
        install(id, &mut table, &mut maps, 3, &hn_image::Loader).unwrap();
    }
    let mut call = |f, args: &[u64]| unsafe { call_guest(&raw mut ctx, f, args) };
    assert_eq!(call(gamepad, &[id, LOCAL + 2]), maps[2].as_ptr() as u64);
    assert_eq!(call(gamepad, &[id, LOCAL + 3]), maps[0].as_ptr() as u64);
    let p = b"hello";
    assert_eq!(call(submit, &[id, 42, p.as_ptr() as u64, 5, 1]) as i32, -3);
    assert_eq!(call(submit, &[id, MACHINE, p.as_ptr() as u64, 5, 1]), 5);
    let mut data = [0u8; 8];
    let mut peer = 0u64;
    let mut args = [id, data.as_mut_ptr() as u64, 8, &raw mut peer as u64, 2];
    assert_eq!(call(receive, &args), 0);
    args[4] = 1;
    assert_eq!(call(receive, &args), 5);
    assert_eq!(peer, MACHINE);
    assert_eq!(&data[..5], p);
    assert_eq!(call(receive, &args), 0);
    detach(id);
}

#[test]
fn names_of_rules_are_words() {
    use hn_abi::{GuestCtx, call_guest};
    let mut stack = [0u64; 64];
    let mut ctx = GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(64) as u64;
    let mut ask = |key: &str, room: usize| {
        let key: Vec<u8> = key.bytes().chain([0]).collect();
        let mut out = [0xaaaau16; 33];
        let args = [1, key.as_ptr() as u64, out.as_mut_ptr() as u64, room as u64];
        let answer = unsafe { call_guest(&raw mut ctx, words, &args) } as u8;
        assert!(out[room..].iter().all(|&u| u == 0xaaaa), "past its room");
        if answer == 0 {
            assert_eq!(out, [0xaaaa; 33], "nothing is written with a 0");
            return None;
        }
        let end = out.iter().position(|&u| u == 0).unwrap();
        Some(String::from_utf16(&out[..end]).unwrap())
    };
    for (i, (key, name)) in RULES.iter().enumerate() {
        assert!(key.starts_with('$') && !name.contains(['$', '_']));
        assert!(RULES[..i].iter().all(|(other, _)| other != key));
        // The engine's own room for a name.
        assert_eq!(ask(key, 32).as_deref(), Some(*name));
    }
    assert_eq!(ask("$slayer", 32).unwrap(), "Slayer");
    assert_eq!(ask("$slayer", 7).unwrap(), "Slayer");
    assert_eq!(ask("$slayer", 6), None);
    // Plain names, and keys that today's app has no words for either.
    for key in [
        "",
        "$",
        "$slaye",
        "$slayer_desc",
        "1v1 BR",
        "$PRE_GAME",
        "HELP_ROSTER",
    ] {
        assert_eq!(ask(key, 32), None, "{key}");
    }
}

/// Every key in the collection's Halo 2 rule files has its words.
#[test]
#[ignore = "needs HN_COLLECTION, the folder with halo2"]
fn every_rule_file_has_words() {
    let root = std::env::var_os("HN_COLLECTION").expect("HN_COLLECTION");
    let mut seen = std::collections::BTreeSet::new();
    for folder in ["game_variants", "hopper_game_variants"] {
        let folder = std::path::Path::new(&root).join("halo2").join(folder);
        for file in std::fs::read_dir(folder).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            let units = bytes[4..68].as_chunks::<2>().0.iter();
            let name: Vec<u16> = units
                .map(|u| u16::from_le_bytes(*u))
                .take_while(|&u| u != 0)
                .collect();
            let name = String::from_utf16(&name).unwrap();
            if name.starts_with('$') {
                assert!(RULES.iter().any(|(key, _)| *key == name), "{name}");
                seen.insert(name);
            }
        }
    }
    assert_eq!(seen.len(), RULES.len());
}
