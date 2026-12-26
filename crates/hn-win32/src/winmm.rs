//! `winmm`: its clock, and a machine without its old wave devices. The engines' sound goes through XAudio2.
use hn_abi::{HostFunction, host_fn, host_table};

const BAD_DEVICE: u32 = 2;
const INVALID_HANDLE: u32 = 5;
const NOT_POSSIBLE: u32 = 97;

host_fn! {
    fn timeGetTime() -> u32 {
        // The same clock as GetTickCount.
        crate::time::tick_count_ms() as u32
    }
}
host_fn! {
    /// macOS' waits are finer than a millisecond already.
    fn timeBeginPeriod(milliseconds: u32) -> u32 {
        if milliseconds == 0 { NOT_POSSIBLE } else { 0 }
    }
}
host_fn! {
    fn timeEndPeriod(milliseconds: u32) -> u32 {
        if milliseconds == 0 { NOT_POSSIBLE } else { 0 }
    }
}

macro_rules! always {
    ($answer:ident: $($name:ident)*) => { $(host_fn! { fn $name() -> u32 { $answer } })* };
}
const NONE: u32 = 0;
always! { NONE: waveInGetNumDevs waveOutGetNumDevs }
always! { BAD_DEVICE: waveInOpen waveOutOpen waveInGetDevCapsW waveOutGetDevCapsW }
always! { INVALID_HANDLE: waveInAddBuffer waveInClose waveInPrepareHeader waveInReset waveInStart waveInUnprepareHeader
waveOutClose waveOutGetPosition waveOutPause waveOutPrepareHeader waveOutReset waveOutRestart waveOutSetVolume
waveOutUnprepareHeader waveOutWrite }

pub static WINMM: &[HostFunction] = host_table! {
    "WINMM.dll": timeGetTime, timeBeginPeriod, timeEndPeriod, waveInGetNumDevs, waveOutGetNumDevs, waveInOpen, waveOutOpen,
        waveInGetDevCapsW, waveOutGetDevCapsW, waveInAddBuffer, waveInClose, waveInPrepareHeader, waveInReset, waveInStart,
        waveInUnprepareHeader, waveOutClose, waveOutGetPosition, waveOutPause, waveOutPrepareHeader, waveOutReset,
        waveOutRestart, waveOutSetVolume, waveOutUnprepareHeader, waveOutWrite
};
