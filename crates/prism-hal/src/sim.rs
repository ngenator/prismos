use crate::types::{
    AudioEvent, BtStatus, ChimeKind, Gesture, ImuSample, Telemetry, WifiProfile, WifiStatus,
    DISPLAY_HEIGHT, DISPLAY_WIDTH, FRAMEBUFFER_RGBA_LEN,
};
use crate::{
    AudioBackend, BluetoothBackend, CameraBackend, DisplayBackend, HardwareHal, ImuBackend,
    InputBackend, MicBackend, PowerThermalBackend, ProximityWinkBackend, WifiBackend,
};
use anyhow::Result;
use png::{BitDepth, ColorType, Encoder};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn framebuffer_to_png(rgba: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = Encoder::new(&mut out, DISPLAY_WIDTH as u32, DISPLAY_HEIGHT as u32);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(rgba)?;
    }
    Ok(out)
}

#[derive(Debug)]
pub struct SimState {
    pub framebuffer: Vec<u8>,
    pub frame_rev: u64,
    pub brightness: u8,
    pub display_on: bool,
    pub gestures: VecDeque<Gesture>,
    pub audio_events: VecDeque<AudioEvent>,
    pub next_audio_id: u64,
    pub muted: bool,
    pub battery_pct: u8,
    pub charging: bool,
    pub temp_c: f32,
    pub ram_used_mb: u32,
    pub ram_total_mb: u32,
    pub wifi_enabled: bool,
    pub wifi_connected: bool,
    pub wifi_ssid: Option<String>,
    pub wifi_profiles: Vec<WifiProfile>,
    pub imu: ImuSample,
    pub ambient_lux: f32,
    pub wink_pending: bool,
    pub boot_instant: Instant,
    pub last_photo_path: Option<String>,
}

impl Default for SimState {
    fn default() -> Self {
        Self {
            framebuffer: vec![0u8; FRAMEBUFFER_RGBA_LEN],
            frame_rev: 0,
            brightness: 80,
            display_on: true,
            gestures: VecDeque::new(),
            audio_events: VecDeque::new(),
            next_audio_id: 1,
            muted: false,
            battery_pct: 82,
            charging: false,
            temp_c: 36.5,
            ram_used_mb: 34,
            ram_total_mb: 2048,
            wifi_enabled: true,
            wifi_connected: true,
            wifi_ssid: Some("PrismLab-2.4G".to_string()),
            wifi_profiles: vec![WifiProfile {
                ssid: "PrismLab-2.4G".to_string(),
                psk: String::new(),
                priority: 100,
            }],
            imu: ImuSample {
                pitch_deg: 0.0,
                roll_deg: 0.0,
                yaw_deg: 0.0,
                tilt_wake: false,
            },
            ambient_lux: 240.0,
            wink_pending: false,
            boot_instant: Instant::now(),
            last_photo_path: None,
        }
    }
}

#[derive(Clone)]
pub struct SimHal {
    pub state: Arc<Mutex<SimState>>,
}

impl Default for SimHal {
    fn default() -> Self {
        Self::new()
    }
}

impl SimHal {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(SimState::default())),
        }
    }

    pub fn inject_gesture(&self, g: Gesture) {
        if let Ok(mut s) = self.state.lock() {
            s.gestures.push_back(g);
        }
    }

    pub fn snapshot_rgba(&self) -> (u64, bool, u8, Vec<u8>) {
        let s = self.state.lock().unwrap();
        (s.frame_rev, s.display_on, s.brightness, s.framebuffer.clone())
    }

    pub fn snapshot_png(&self) -> Result<Vec<u8>> {
        let (_, display_on, brightness, rgba) = self.snapshot_rgba();
        if !display_on || brightness == 0 {
            let mut blank = vec![0u8; FRAMEBUFFER_RGBA_LEN];
            for px in blank.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            return framebuffer_to_png(&blank);
        }
        framebuffer_to_png(&rgba)
    }

    pub fn drain_audio_events(&self) -> Vec<AudioEvent> {
        let mut s = self.state.lock().unwrap();
        s.audio_events.drain(..).collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_env(
        &self,
        battery_pct: Option<u8>,
        charging: Option<bool>,
        temp_c: Option<f32>,
        wifi_enabled: Option<bool>,
        imu: Option<ImuSample>,
        ambient_lux: Option<f32>,
        wink: Option<bool>,
    ) {
        let mut s = self.state.lock().unwrap();
        if let Some(b) = battery_pct {
            s.battery_pct = b.min(100);
        }
        if let Some(c) = charging {
            s.charging = c;
        }
        if let Some(t) = temp_c {
            s.temp_c = t.clamp(-10.0, 95.0);
        }
        if let Some(w) = wifi_enabled {
            s.wifi_enabled = w;
            s.wifi_connected = w && !s.wifi_profiles.is_empty();
            s.wifi_ssid = if s.wifi_connected {
                s.wifi_profiles.first().map(|p| p.ssid.clone())
            } else {
                None
            };
        }
        if let Some(sample) = imu {
            s.imu = sample;
        }
        if let Some(lux) = ambient_lux {
            s.ambient_lux = lux.max(0.0);
        }
        if wink == Some(true) {
            s.wink_pending = true;
        }
    }
}

impl DisplayBackend for SimHal {
    fn present_rgba(&mut self, rgba: &[u8]) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        let len = rgba.len().min(FRAMEBUFFER_RGBA_LEN);
        s.framebuffer[..len].copy_from_slice(&rgba[..len]);
        s.frame_rev = s.frame_rev.wrapping_add(1);
        Ok(())
    }

    fn set_brightness(&mut self, pct: u8) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.brightness = pct.min(100);
        Ok(())
    }

    fn brightness(&self) -> u8 {
        self.state.lock().unwrap().brightness
    }

    fn set_power(&mut self, on: bool) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.display_on = on;
        s.frame_rev = s.frame_rev.wrapping_add(1);
        Ok(())
    }

    fn is_on(&self) -> bool {
        self.state.lock().unwrap().display_on
    }
}

impl InputBackend for SimHal {
    fn poll_gestures(&mut self) -> Vec<Gesture> {
        let mut s = self.state.lock().unwrap();
        s.gestures.drain(..).collect()
    }
}

impl PowerThermalBackend for SimHal {
    fn telemetry(&self) -> Telemetry {
        let s = self.state.lock().unwrap();
        let throttled = s.temp_c >= 52.0;
        let cpu_freq_mhz = if throttled { 300 } else { 1200 };
        Telemetry {
            battery_pct: s.battery_pct,
            charging: s.charging,
            temp_c: s.temp_c,
            cpu_freq_mhz,
            throttled,
            ram_used_mb: s.ram_used_mb,
            ram_total_mb: s.ram_total_mb,
            uptime_secs: s.boot_instant.elapsed().as_secs(),
            hardware_rev: "SIM-XE-C".to_string(),
            kernel_version: "sim-3.4.94-notle".to_string(),
        }
    }
}

impl WifiBackend for SimHal {
    fn wifi_status(&self) -> WifiStatus {
        let s = self.state.lock().unwrap();
        WifiStatus {
            enabled: s.wifi_enabled,
            connected: s.wifi_connected,
            ssid: s.wifi_ssid.clone(),
            ip: if s.wifi_connected {
                Some("192.168.1.42".to_string())
            } else {
                None
            },
            rssi_dbm: if s.wifi_connected { Some(-54) } else { None },
            usb_ip: Some("172.16.42.1".to_string()),
        }
    }

    fn profiles(&self) -> Vec<WifiProfile> {
        self.state.lock().unwrap().wifi_profiles.clone()
    }

    fn add_profile(&mut self, profile: WifiProfile) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.wifi_profiles.retain(|p| p.ssid != profile.ssid);
        let ssid = profile.ssid.clone();
        s.wifi_profiles.push(profile);
        s.wifi_profiles.sort_by_key(|a| std::cmp::Reverse(a.priority));
        if s.wifi_enabled {
            s.wifi_connected = true;
            s.wifi_ssid = Some(ssid);
        }
        Ok(())
    }

    fn remove_profile(&mut self, ssid: &str) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.wifi_profiles.retain(|p| p.ssid != ssid);
        if s.wifi_ssid.as_deref() == Some(ssid) {
            s.wifi_ssid = s.wifi_profiles.first().map(|p| p.ssid.clone());
            s.wifi_connected = s.wifi_enabled && s.wifi_ssid.is_some();
        }
        Ok(())
    }

    fn set_enabled(&mut self, enabled: bool) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.wifi_enabled = enabled;
        s.wifi_connected = enabled && !s.wifi_profiles.is_empty();
        s.wifi_ssid = if s.wifi_connected {
            s.wifi_profiles.first().map(|p| p.ssid.clone())
        } else {
            None
        };
        Ok(())
    }
}

impl AudioBackend for SimHal {
    fn play_chime(&mut self, kind: ChimeKind) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.muted {
            return Ok(());
        }
        let (freq_hz, duration_ms, name) = match kind {
            ChimeKind::Tap => (880, 45, "tap"),
            ChimeKind::Notify => (1046, 140, "notify"),
            ChimeKind::Success => (1318, 220, "success"),
            ChimeKind::Alert => (660, 260, "alert"),
            ChimeKind::Error => (330, 300, "error"),
            ChimeKind::Wake => (587, 90, "wake"),
        };
        let id = s.next_audio_id;
        s.next_audio_id += 1;
        s.audio_events.push_back(AudioEvent {
            id,
            kind: name.to_string(),
            freq_hz,
            duration_ms,
            timestamp_ms: now_epoch_ms(),
        });
        while s.audio_events.len() > 64 {
            s.audio_events.pop_front();
        }
        Ok(())
    }

    fn play_tone(&mut self, freq_hz: u32, duration_ms: u32) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.muted {
            return Ok(());
        }
        let id = s.next_audio_id;
        s.next_audio_id += 1;
        s.audio_events.push_back(AudioEvent {
            id,
            kind: "tone".to_string(),
            freq_hz: freq_hz.clamp(80, 8000),
            duration_ms: duration_ms.clamp(20, 2000),
            timestamp_ms: now_epoch_ms(),
        });
        while s.audio_events.len() > 64 {
            s.audio_events.pop_front();
        }
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) {
        self.state.lock().unwrap().muted = muted;
    }

    fn is_muted(&self) -> bool {
        self.state.lock().unwrap().muted
    }
}

impl ImuBackend for SimHal {
    fn sample(&self) -> ImuSample {
        self.state.lock().unwrap().imu
    }
}

impl ProximityWinkBackend for SimHal {
    fn ambient_lux(&self) -> f32 {
        self.state.lock().unwrap().ambient_lux
    }

    fn take_wink_event(&mut self) -> bool {
        let mut s = self.state.lock().unwrap();
        let w = s.wink_pending;
        s.wink_pending = false;
        w
    }
}

impl MicBackend for SimHal {
    fn is_supported(&self) -> bool {
        false
    }
}

impl CameraBackend for SimHal {
    fn is_supported(&self) -> bool {
        false
    }

    fn capture_placeholder(&mut self, save_path: &str) -> Result<String> {
        let mut s = self.state.lock().unwrap();
        s.last_photo_path = Some(save_path.to_string());
        Ok(save_path.to_string())
    }
}

impl BluetoothBackend for SimHal {
    fn bt_status(&self) -> BtStatus {
        BtStatus {
            supported: false,
            enabled: false,
            connected_device: None,
        }
    }
}

impl HardwareHal for SimHal {
    fn mode_name(&self) -> &'static str {
        "sim"
    }

    fn drain_audio_events(&mut self) -> Vec<AudioEvent> {
        SimHal::drain_audio_events(self)
    }

    fn snapshot_png(&self) -> Result<Vec<u8>> {
        SimHal::snapshot_png(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thermal_throttle_kicks_in_at_52c() {
        let hal = SimHal::new();
        assert!(!hal.telemetry().throttled);
        assert_eq!(hal.telemetry().cpu_freq_mhz, 1200);
        hal.update_env(None, None, Some(56.0), None, None, None, None);
        assert!(hal.telemetry().throttled);
        assert_eq!(hal.telemetry().cpu_freq_mhz, 300);
    }

    #[test]
    fn png_encoding_outputs_valid_header() {
        let hal = SimHal::new();
        let png = hal.snapshot_png().unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }
}
