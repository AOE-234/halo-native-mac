//! The controllers that Apple's GameController framework does not read, or not well: found and moved through macOS's own
//! IOKit, IOUSBHost and CoreBluetooth. And, in `classic`, pairing those that macOS reads by itself afterwards. What the bytes mean is in [`proto`](crate::proto).
mod ble;
mod cf;
mod classic;
mod hid;
mod runner;
mod usb;

pub(crate) use ble::{callers as switch_2_callers, state as bluetooth_state};
pub(crate) use cf::open_bluetooth_settings;
pub(crate) use classic::Classic;
pub(crate) use runner::{Msg, Runner, Told, Which, at_exit, fast_queue};
