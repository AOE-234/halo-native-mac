//! Strings for the controller and dictation screens.
pub const CONNECTING: &str = "Connecting";
pub const FAILED: &str = "Couldn’t connect";
pub const MAC_CONNECT: &str = "Click Connect on Mac";
pub const XBOX_SEARCH: &str = "Looking for controllers";
pub const XBOX_FAILED: &str = "Couldn’t connect · Hold again until it flashes fast";
pub const XBOX_ASK: &str = "If your Mac asks, click Connect";
pub const XBOX_JOIN: &str = "Press a button to join";
pub const XBOX_BRIEF: &str = "Turn on, then hold top button.";
pub const CABLE: &str = "Couldn’t connect · Turn it off and try again";
pub const BT_OFF: &str = "Bluetooth is off · Turn on Bluetooth on your Mac";
pub const BT_DENIED: &str = "Bluetooth blocked. Use a cable.";
pub const BT_HALF: &str = "Joy-Cons need Bluetooth.";
pub const HALF_RETRY: &str = "Hold the side button again.";
#[rustfmt::skip]
pub const BT_USAGE: &str = "Halo uses Bluetooth to find and connect your controllers.";

pub const VOICE: &str = "Voice typing";
pub const ASK: &str = "Click Allow on Mac.";
pub const NO_MIC_ACCESS: &str = "Mic blocked. Type your name.";
pub const NO_SPEECH: &str = "Voice blocked. Type your name.";
pub const NO_MIC: &str = "No mic. Open lid or type.";
pub const LOCAL_ONLY: &str = "Voice not ready. Type instead.";
pub const BROKEN: &str = "Voice unavailable. Type instead.";
#[rustfmt::skip]
pub const MIC_USAGE: &str = "Halo listens only when you use voice typing for a player name. Audio is never saved.";
#[rustfmt::skip]
pub const SPEECH_USAGE: &str = "Halo turns your spoken name into text on this Mac. Audio is never saved.";
