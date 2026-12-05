//! Finds the processes that are making sound

use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, DEVICE_STATE_ACTIVE, IAudioSessionControl, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::core::{Interface, Result};

/// Returns the processes that are making sound right now, on any output device
pub fn playing_processes() -> Vec<u32> {
    let sessions = output_devices()
        .unwrap_or_default()
        .into_iter()
        .flat_map(|device| sessions_on(&device).unwrap_or_default());
    sessions
        .filter(is_playing)
        .filter_map(|session| process_of(&session))
        .collect()
}

/// Lists the output devices that are plugged in and enabled
fn output_devices() -> Result<Vec<IMMDevice>> {
    // SAFETY: COM is initialized on this thread before the enumerator is created, and repeat
    // initializations on the same thread are harmless
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devices = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        (0..devices.GetCount()?)
            .map(|index| devices.Item(index))
            .collect()
    }
}

/// Lists the audio sessions apps have opened on a device
fn sessions_on(device: &IMMDevice) -> Result<Vec<IAudioSessionControl>> {
    // SAFETY: the device is a live COM object
    unsafe {
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        (0..sessions.GetCount()?)
            .map(|index| sessions.GetSession(index))
            .collect()
    }
}

/// Returns whether a session is making sound right now
fn is_playing(session: &IAudioSessionControl) -> bool {
    // Apps often keep a silent session active, so the level is checked too
    // SAFETY: the session is a live COM object
    unsafe {
        let active = session.GetState() == Ok(AudioSessionStateActive);
        let level = session
            .cast::<IAudioMeterInformation>()
            .and_then(|meter| meter.GetPeakValue());
        active && level.is_ok_and(|level| level > 0.0)
    }
}

/// Returns the process a session belongs to, or nothing for system sounds
fn process_of(session: &IAudioSessionControl) -> Option<u32> {
    let session = session.cast::<IAudioSessionControl2>().ok()?;
    // SAFETY: the session is a live COM object
    let process = unsafe { session.GetProcessId() }.ok()?;
    (process != 0).then_some(process)
}
