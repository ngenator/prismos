pub mod gesture;
pub mod linux;
pub mod sim;
pub mod types;

pub use gesture::GestureRecognizer;
pub use linux::LinuxHal;
pub use sim::{framebuffer_to_png, now_epoch_ms, SimHal, SimState};
pub use types::*;

use anyhow::Result;

pub trait DisplayBackend: Send {
    fn present_rgba(&mut self, rgba: &[u8]) -> Result<()>;
    fn set_brightness(&mut self, pct: u8) -> Result<()>;
    fn brightness(&self) -> u8;
    fn set_power(&mut self, on: bool) -> Result<()>;
    fn is_on(&self) -> bool;
}

pub trait InputBackend: Send {
    fn poll_gestures(&mut self) -> Vec<Gesture>;
}

pub trait PowerThermalBackend: Send {
    fn telemetry(&self) -> Telemetry;
}

pub trait WifiBackend: Send {
    fn wifi_status(&self) -> WifiStatus;
    fn profiles(&self) -> Vec<WifiProfile>;
    fn add_profile(&mut self, profile: WifiProfile) -> Result<()>;
    fn remove_profile(&mut self, ssid: &str) -> Result<()>;
    fn set_enabled(&mut self, enabled: bool) -> Result<()>;
}

pub trait AudioBackend: Send {
    fn play_chime(&mut self, kind: ChimeKind) -> Result<()>;
    fn play_tone(&mut self, freq_hz: u32, duration_ms: u32) -> Result<()>;
    fn set_muted(&mut self, muted: bool);
    fn is_muted(&self) -> bool;
}

/// v2-ready IMU interface (MPU-9150 on Glass XE).
pub trait ImuBackend: Send {
    fn sample(&self) -> ImuSample;
}

/// v2-ready ambient light and wink proximity sensor interface (LTR-506 on Glass XE).
pub trait ProximityWinkBackend: Send {
    fn ambient_lux(&self) -> f32;
    fn take_wink_event(&mut self) -> bool;
}

/// v2-ready microphone capture interface.
pub trait MicBackend: Send {
    fn is_supported(&self) -> bool;
}

/// v2-ready camera interface (OV5680 / TI Ducati DOMX on Glass XE).
pub trait CameraBackend: Send {
    fn is_supported(&self) -> bool;
    fn capture_placeholder(&mut self, save_path: &str) -> Result<String>;
}

/// v2-ready Bluetooth interface (BCM4330 UART on Glass XE).
pub trait BluetoothBackend: Send {
    fn bt_status(&self) -> BtStatus;
}

pub trait HardwareHal:
    DisplayBackend
    + InputBackend
    + PowerThermalBackend
    + WifiBackend
    + AudioBackend
    + ImuBackend
    + ProximityWinkBackend
    + MicBackend
    + CameraBackend
    + BluetoothBackend
    + Send
{
    fn mode_name(&self) -> &'static str;
    fn drain_audio_events(&mut self) -> Vec<AudioEvent>;
    fn snapshot_png(&self) -> Result<Vec<u8>>;
}
