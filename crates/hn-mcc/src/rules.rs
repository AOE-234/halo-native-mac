//! What differs between the engines, as data. Each engine's crate fills one of these in.
use hn_abi::services::{MatchOptions, Title};

/// One of the engine's modes and how many may play it.
/// For the missions of the engines that hand over a last checkpoint after they were told to end.
pub const LAST_CHECKPOINT_MS: u64 = 10_000;

#[derive(Clone, Copy, Debug)]
pub struct ModeRules {
    /// 1 campaign, 2 Spartan Ops, 3 multiplayer and Forge, 5 Firefight.
    pub mode: i32,
    pub fewest: u32,
    pub most: u32,
    /// The start options also name the campaign as a whole.
    pub names_campaign: bool,
    /// Needs a rule file.
    pub needs_variant: bool,
    /// How long the engine may take to end this mode, in milliseconds. It is left behind then, with what it has not
    /// written yet.
    pub leave_ms: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct EngineRules {
    pub title: Title,
    /// The engine's folder in the collection, which is also the name of its file without `.dll`.
    pub folder: &'static str,
    pub modes: &'static [ModeRules],
    /// The kind of rule file that means Forge.
    pub editor_kind: i32,
    /// Halo CE and Halo 2: the rule file overwrites the start options, and there are no layout files.
    pub classic: bool,
    /// Only one engine has a second set of armour colours, counted from here.
    pub second_colours: Option<i32>,
    /// Campaign with more players than this needs a change in the engine, see [`Parts::large_groups`](crate::Parts).
    pub campaign_group: u32,
    /// Told what is about to be played, before the engine is asked for anything.
    pub before_start: fn(&MatchOptions),
}

impl EngineRules {
    pub fn mode(&self, mode: i32) -> Option<&'static ModeRules> {
        self.modes.iter().find(|m| m.mode == mode)
    }
}
