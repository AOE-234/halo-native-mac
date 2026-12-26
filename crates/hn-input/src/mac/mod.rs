//! The controllers that Apple's GameController framework does not read, or not well: found and moved through macOS's own
//! IOKit, IOUSBHost and CoreBluetooth. What the bytes mean is in [`proto`](crate::proto).
mod ble;
mod cf;
mod hid;
mod runner;
mod usb;

pub(crate) use ble::state as bluetooth_state;
pub(crate) use cf::open_bluetooth_settings;
pub(crate) use runner::{Msg, Runner, Told, Which, at_exit, fast_queue};
