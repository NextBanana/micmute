//! Microphone control through the Windows Core Audio API.
//!
//! Event driven rather than polling: Windows reports mute changes through
//! `IAudioEndpointVolumeCallback` and device changes through
//! `IMMNotificationClient`. Both callbacks do nothing but post a message to
//! the main window. They run on a foreign thread and must neither block nor
//! call back into the audio API.

use windows::core::{implement, Result, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

use crate::hooks::{post_to_main, MSG_AUDIO_CHANGED, MSG_AUDIO_DEVICE};

// ----------------------------------------------------------------- Callbacks

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeWatcher;

impl IAudioEndpointVolumeCallback_Impl for VolumeWatcher_Impl {
    fn OnNotify(&self, _notify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        post_to_main(MSG_AUDIO_CHANGED, 0, 0);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceWatcher;

impl IMMNotificationClient_Impl for DeviceWatcher_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> Result<()> {
        post_to_main(MSG_AUDIO_DEVICE, 0, 0);
        Ok(())
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
        post_to_main(MSG_AUDIO_DEVICE, 0, 0);
        Ok(())
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
        post_to_main(MSG_AUDIO_DEVICE, 0, 0);
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, _role: ERole, _id: &PCWSTR) -> Result<()> {
        if flow == eCapture {
            post_to_main(MSG_AUDIO_DEVICE, 0, 0);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        // Fires very frequently and has no bearing on the mute state.
        Ok(())
    }
}

// --------------------------------------------------------------------- Audio

pub struct Audio {
    enumerator: IMMDeviceEnumerator,
    device_watcher: Option<IMMNotificationClient>,
    endpoint: Option<IAudioEndpointVolume>,
    volume_watcher: Option<IAudioEndpointVolumeCallback>,
}

impl Audio {
    pub fn new() -> Result<Audio> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let mut audio = Audio {
            enumerator,
            device_watcher: None,
            endpoint: None,
            volume_watcher: None,
        };
        audio.watch_devices();
        audio.bind_default();
        Ok(audio)
    }

    fn watch_devices(&mut self) {
        let client: IMMNotificationClient = DeviceWatcher.into();
        unsafe {
            if self
                .enumerator
                .RegisterEndpointNotificationCallback(&client)
                .is_ok()
            {
                self.device_watcher = Some(client);
            }
        }
    }

    /// Rebinds the volume control of the current default device.
    ///
    /// Called at startup and after every reported device change.
    pub fn bind_default(&mut self) {
        self.release_endpoint();
        unsafe {
            let device = match self
                .enumerator
                .GetDefaultAudioEndpoint(eCapture, eCommunications)
                .or_else(|_| self.enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))
            {
                Ok(d) => d,
                Err(_) => return,
            };
            let Ok(endpoint) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else {
                return;
            };

            let watcher: IAudioEndpointVolumeCallback = VolumeWatcher.into();
            if endpoint.RegisterControlChangeNotify(&watcher).is_ok() {
                self.volume_watcher = Some(watcher);
            }
            self.endpoint = Some(endpoint);
        }
    }

    /// Unregisters the callback before letting go of the endpoint. Without
    /// this the audio system would keep a reference and the callback could
    /// still fire after release.
    fn release_endpoint(&mut self) {
        unsafe {
            if let (Some(endpoint), Some(watcher)) = (&self.endpoint, &self.volume_watcher) {
                let _ = endpoint.UnregisterControlChangeNotify(watcher);
            }
        }
        self.volume_watcher = None;
        self.endpoint = None;
    }

    /// Current state of the default device. `None` when none is reachable.
    pub fn is_muted(&self) -> Option<bool> {
        let endpoint = self.endpoint.as_ref()?;
        unsafe { endpoint.GetMute().ok().map(|b| b.as_bool()) }
    }

    /// Sets the state. Returns whether at least one device was switched.
    pub fn set_muted(&mut self, all_devices: bool, mute: bool) -> bool {
        if all_devices {
            let mut switched = false;
            for endpoint in self.all_endpoints() {
                switched |= unsafe { endpoint.SetMute(mute, std::ptr::null()) }.is_ok();
            }
            return switched;
        }

        if let Some(endpoint) = &self.endpoint {
            if unsafe { endpoint.SetMute(mute, std::ptr::null()) }.is_ok() {
                return true;
            }
        }
        // The endpoint is no longer valid: resolve it again and retry once
        // rather than letting the keypress come to nothing.
        self.bind_default();
        match &self.endpoint {
            Some(endpoint) => unsafe { endpoint.SetMute(mute, std::ptr::null()) }.is_ok(),
            None => false,
        }
    }

    fn all_endpoints(&self) -> Vec<IAudioEndpointVolume> {
        let mut out = Vec::new();
        unsafe {
            let Ok(collection) = self
                .enumerator
                .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
            else {
                return out;
            };
            let count = collection.GetCount().unwrap_or(0);
            for i in 0..count {
                if let Ok(device) = collection.Item(i) {
                    if let Ok(volume) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                        out.push(volume);
                    }
                }
            }
        }
        out
    }

    pub fn shutdown(&mut self) {
        self.release_endpoint();
        unsafe {
            if let Some(client) = &self.device_watcher {
                let _ = self
                    .enumerator
                    .UnregisterEndpointNotificationCallback(client);
            }
        }
        self.device_watcher = None;
    }
}
