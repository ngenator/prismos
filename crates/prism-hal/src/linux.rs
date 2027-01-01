use crate::gesture::GestureRecognizer;
use crate::sim::{framebuffer_to_png, now_epoch_ms};
use crate::types::{
    AudioEvent, BtStatus, ChimeKind, Gesture, ImuSample, Telemetry, WifiProfile, WifiStatus,
    DISPLAY_HEIGHT, DISPLAY_WIDTH, FRAMEBUFFER_RGBA_LEN,
};
use crate::{
    AudioBackend, BluetoothBackend, CameraBackend, DisplayBackend, HardwareHal, ImuBackend,
    InputBackend, MicBackend, PowerThermalBackend, ProximityWinkBackend, WifiBackend,
};
use anyhow::Result;
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Real Linux hardware backend for Google Glass Explorer Edition (XE24 kernel 3.4.94).
pub struct LinuxHal {
    data_dir: PathBuf,
    fb_path: PathBuf,
    fb_file: Option<File>,
    fb_bpp: u32,
    brightness: u8,
    display_on: bool,
    last_rgba: Vec<u8>,
    muted: bool,
    audio_events: VecDeque<AudioEvent>,
    next_audio_id: u64,
    gestures: Arc<Mutex<VecDeque<Gesture>>>,
    wifi_profiles: Vec<WifiProfile>,
    wifi_enabled: bool,
    boot_instant: Instant,
    kernel_version: String,
    hardware_rev: String,
}

impl LinuxHal {
    pub fn new(data_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&data_dir);
        let fb_path = PathBuf::from("/dev/fb0");
        let fb_bpp = detect_fb_bpp().unwrap_or(32);
        let fb_file = OpenOptions::new().write(true).open(&fb_path).ok();
        let wifi_profiles = load_wifi_profiles(&data_dir);
        let kernel_version = fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "unknown".to_string());
        let mem_total = read_mem_mb().1;
        let hardware_rev = if mem_total >= 1500 {
            "XE-C (2GB)".to_string()
        } else {
            "XE-B (1GB)".to_string()
        };

        let gestures = Arc::new(Mutex::new(VecDeque::new()));
        spawn_evdev_reader(gestures.clone());

        Self {
            data_dir,
            fb_path,
            fb_file,
            fb_bpp,
            brightness: 80,
            display_on: true,
            last_rgba: vec![0u8; FRAMEBUFFER_RGBA_LEN],
            muted: false,
            audio_events: VecDeque::new(),
            next_audio_id: 1,
            gestures,
            wifi_profiles,
            wifi_enabled: true,
            boot_instant: Instant::now(),
            kernel_version,
            hardware_rev,
        }
    }

    fn write_panel_enabled(&self, enabled: bool) {
        let val = if enabled { "1\n" } else { "0\n" };
        for path in [
            "/sys/devices/platform/omapdss/display0/enabled",
            "/sys/class/graphics/fb0/blank",
        ] {
            if Path::new(path).exists() {
                let to_write = if path.ends_with("blank") {
                    if enabled { "0\n" } else { "1\n" }
                } else {
                    val
                };
                let _ = fs::write(path, to_write);
            }
        }
    }
}

fn detect_fb_bpp() -> Option<u32> {
    let raw = fs::read_to_string("/sys/class/graphics/fb0/bits_per_pixel").ok()?;
    raw.trim().parse::<u32>().ok()
}

fn read_first_number(paths: &[&str]) -> Option<f32> {
    for p in paths {
        if let Ok(text) = fs::read_to_string(p) {
            if let Ok(v) = text.trim().parse::<f32>() {
                return Some(v);
            }
        }
    }
    None
}

fn read_mem_mb() -> (u32, u32) {
    let Ok(meminfo) = fs::read_to_string("/proc/meminfo") else {
        return (0, 1024);
    };
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in meminfo.lines() {
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("MemTotal:") => {
                total_kb = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            Some("MemAvailable:") | Some("MemFree:") if avail_kb == 0 => {
                avail_kb = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            _ => {}
        }
    }
    let total_mb = (total_kb / 1024) as u32;
    let used_mb = (total_kb.saturating_sub(avail_kb) / 1024) as u32;
    (used_mb, total_mb.max(1))
}

fn read_battery() -> (u8, bool) {
    let mut pct = 100u8;
    let mut charging = false;
    if let Ok(entries) = fs::read_dir("/sys/class/power_supply") {
        for entry in entries.flatten() {
            let dir = entry.path();
            let cap = dir.join("capacity");
            if cap.exists() {
                if let Ok(text) = fs::read_to_string(&cap) {
                    if let Ok(v) = text.trim().parse::<u8>() {
                        pct = v.min(100);
                    }
                }
            }
            let status = dir.join("status");
            if status.exists() {
                if let Ok(text) = fs::read_to_string(&status) {
                    let s = text.trim().to_ascii_lowercase();
                    if s == "charging" || s == "full" {
                        charging = true;
                    }
                }
            }
        }
    }
    (pct, charging)
}

fn read_iface_ip(iface: &str) -> Option<String> {
    let out = Command::new("ip")
        .args(["-4", "-o", "addr", "show", iface])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for token in text.split_whitespace() {
        if token.contains('.') && token.contains('/') {
            return token.split('/').next().map(|s| s.to_string());
        }
    }
    None
}

fn load_wifi_profiles(data_dir: &Path) -> Vec<WifiProfile> {
    let path = data_dir.join("wifi.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_wifi_profiles(data_dir: &Path, profiles: &[WifiProfile]) -> Result<()> {
    let path = data_dir.join("wifi.json");
    fs::write(path, serde_json::to_string_pretty(profiles)?)?;
    // Also render wpa_supplicant.conf for Glass BCM4330 helper script.
    let mut conf = String::from("ctrl_interface=/var/run/wpa_supplicant\nupdate_config=1\n\n");
    for p in profiles {
        conf.push_str("network={\n");
        conf.push_str(&format!("    ssid=\"{}\"\n", p.ssid.replace('"', "\\\"")));
        if p.psk.is_empty() {
            conf.push_str("    key_mgmt=NONE\n");
        } else {
            conf.push_str(&format!("    psk=\"{}\"\n", p.psk.replace('"', "\\\"")));
        }
        conf.push_str(&format!("    priority={}\n", p.priority));
        conf.push_str("}\n\n");
    }
    let _ = fs::write(data_dir.join("wpa_supplicant.conf"), conf);
    Ok(())
}

/// Spawn background threads reading Linux `/dev/input/event*` devices (Synaptics touchpad & buttons).
fn spawn_evdev_reader(queue: Arc<Mutex<VecDeque<Gesture>>>) {
    let Ok(entries) = fs::read_dir("/dev/input") else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.starts_with("event") {
            continue;
        }
        let q = queue.clone();
        std::thread::spawn(move || {
            let Ok(mut file) = File::open(&path) else {
                return;
            };
            // On 32-bit armv7 Linux kernel 3.4, `struct input_event` is 16 bytes:
            // timeval (8 bytes), type (u16), code (u16), value (i32).
            let mut buf = [0u8; 16];
            let mut rec = GestureRecognizer::new();
            let mut x = 0.0f32;
            let mut y = 0.0f32;
            let mut contacts = 1u8;
            let mut touching = false;

            loop {
                if let Ok(n) = file.read(&mut buf) {
                    if n != 16 {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                        continue;
                    }
                    let ev_type = u16::from_le_bytes([buf[8], buf[9]]);
                    let ev_code = u16::from_le_bytes([buf[10], buf[11]]);
                    let ev_val = i32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
                    let now = now_epoch_ms();

                    match ev_type {
                        // EV_KEY
                        1 => match ev_code {
                            // BTN_TOUCH
                            330 => {
                                if ev_val == 1 {
                                    touching = true;
                                    rec.touch_down(x, y, contacts, now);
                                } else if ev_val == 0 {
                                    touching = false;
                                    if let Some(g) = rec.touch_up(now) {
                                        if let Ok(mut guard) = q.lock() {
                                            guard.push_back(g);
                                        }
                                    }
                                }
                            }
                            // KEY_CAMERA (212) or KEY_F1 (59)
                            212 if ev_val == 1 => {
                                if let Ok(mut guard) = q.lock() {
                                    guard.push_back(Gesture::CameraPress);
                                }
                            }
                            // KEY_POWER (116)
                            116 if ev_val == 1 => {
                                if let Ok(mut guard) = q.lock() {
                                    guard.push_back(Gesture::PowerPress);
                                }
                            }
                            _ => {}
                        },
                        // EV_ABS (Synaptics touchpad on Glass XE)
                        3 => match ev_code {
                            // ABS_X / ABS_MT_POSITION_X
                            0 | 53 => x = (ev_val as f32) * 0.4,
                            // ABS_Y / ABS_MT_POSITION_Y
                            1 | 54 => y = (ev_val as f32) * 0.4,
                            // ABS_MT_TRACKING_ID
                            57 => {
                                if ev_val >= 0 {
                                    contacts = contacts.saturating_add(1).min(5);
                                } else {
                                    contacts = contacts.saturating_sub(1);
                                }
                            }
                            _ => {}
                        },
                        // EV_SYN
                        0 => {
                            if touching {
                                rec.touch_move(x, y, contacts.max(1));
                            }
                            if let Some(g) = rec.poll(now) {
                                if let Ok(mut guard) = q.lock() {
                                    guard.push_back(g);
                                }
                            }
                        }
                        _ => {}
                    }
                } else {
                    break;
                }
            }
        });
    }
}

fn spawn_tone_aplay(freq_hz: u32, duration_ms: u32) {
    std::thread::spawn(move || {
        let sample_rate = 16000u32;
        let samples = ((sample_rate as u64 * duration_ms as u64) / 1000) as usize;
        let mut pcm = Vec::with_capacity(samples * 2);
        for i in 0..samples {
            let t = i as f32 / sample_rate as f32;
            let env = (1.0 - (i as f32 / samples.max(1) as f32)).powf(0.4);
            let s = (2.0 * std::f32::consts::PI * freq_hz as f32 * t).sin() * env * 12000.0;
            pcm.extend_from_slice(&(s as i16).to_le_bytes());
        }
        if let Ok(mut child) = Command::new("aplay")
            .args(["-q", "-f", "S16_LE", "-r", "16000", "-c", "1"])
            .stdin(std::process::Stdio::piped())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(&pcm);
            }
            let _ = child.wait();
        }
    });
}

impl DisplayBackend for LinuxHal {
    fn present_rgba(&mut self, rgba: &[u8]) -> Result<()> {
        let len = rgba.len().min(FRAMEBUFFER_RGBA_LEN);
        self.last_rgba[..len].copy_from_slice(&rgba[..len]);
        if !self.display_on {
            return Ok(());
        }
        if self.fb_file.is_none() && self.fb_path.exists() {
            self.fb_file = OpenOptions::new().write(true).open(&self.fb_path).ok();
        }
        let scale = (self.brightness as f32 / 100.0).clamp(0.0, 1.0);
        if let Some(ref mut fb) = self.fb_file {
            let _ = fb.seek(SeekFrom::Start(0));
            if self.fb_bpp == 16 {
                let mut rgb565 = Vec::with_capacity(DISPLAY_WIDTH * DISPLAY_HEIGHT * 2);
                for px in self.last_rgba.chunks_exact(4) {
                    let r = ((px[0] as f32 * scale) as u16) >> 3;
                    let g = ((px[1] as f32 * scale) as u16) >> 2;
                    let b = ((px[2] as f32 * scale) as u16) >> 3;
                    let val = (r << 11) | (g << 5) | b;
                    rgb565.extend_from_slice(&val.to_le_bytes());
                }
                let _ = fb.write_all(&rgb565);
            } else {
                let mut bgra = Vec::with_capacity(FRAMEBUFFER_RGBA_LEN);
                for px in self.last_rgba.chunks_exact(4) {
                    bgra.push((px[2] as f32 * scale) as u8);
                    bgra.push((px[1] as f32 * scale) as u8);
                    bgra.push((px[0] as f32 * scale) as u8);
                    bgra.push(0xFF);
                }
                let _ = fb.write_all(&bgra);
            }
        }
        Ok(())
    }

    fn set_brightness(&mut self, pct: u8) -> Result<()> {
        self.brightness = pct.min(100);
        Ok(())
    }

    fn brightness(&self) -> u8 {
        self.brightness
    }

    fn set_power(&mut self, on: bool) -> Result<()> {
        if self.display_on != on {
            self.display_on = on;
            self.write_panel_enabled(on);
        }
        Ok(())
    }

    fn is_on(&self) -> bool {
        self.display_on
    }
}

impl InputBackend for LinuxHal {
    fn poll_gestures(&mut self) -> Vec<Gesture> {
        if let Ok(mut guard) = self.gestures.lock() {
            guard.drain(..).collect()
        } else {
            Vec::new()
        }
    }
}

impl PowerThermalBackend for LinuxHal {
    fn telemetry(&self) -> Telemetry {
        let (battery_pct, charging) = read_battery();
        let raw_temp = read_first_number(&[
            "/sys/class/thermal/thermal_zone0/temp",
            "/sys/devices/platform/omap_temp_sensor.0/temp1_input",
        ])
        .unwrap_or(38_000.0);
        let temp_c = if raw_temp > 1000.0 {
            raw_temp / 1000.0
        } else {
            raw_temp
        };
        let cpu_khz = read_first_number(&[
            "/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq",
        ])
        .unwrap_or(1_200_000.0);
        let cpu_freq_mhz = (cpu_khz / 1000.0) as u32;
        let throttled = temp_c >= 52.0 || cpu_freq_mhz <= 350;
        let (ram_used_mb, ram_total_mb) = read_mem_mb();

        Telemetry {
            battery_pct,
            charging,
            temp_c,
            cpu_freq_mhz,
            throttled,
            ram_used_mb,
            ram_total_mb,
            uptime_secs: self.boot_instant.elapsed().as_secs(),
            hardware_rev: self.hardware_rev.clone(),
            kernel_version: self.kernel_version.clone(),
        }
    }
}

impl WifiBackend for LinuxHal {
    fn wifi_status(&self) -> WifiStatus {
        let ip = read_iface_ip("wlan0");
        let usb_ip = read_iface_ip("usb0");
        let ssid = Command::new("wpa_cli")
            .args(["-i", "wlan0", "status"])
            .output()
            .ok()
            .and_then(|out| {
                let s = String::from_utf8_lossy(&out.stdout);
                s.lines()
                    .find(|l| l.starts_with("ssid="))
                    .map(|l| l.trim_start_matches("ssid=").to_string())
            });
        WifiStatus {
            enabled: self.wifi_enabled,
            connected: ip.is_some(),
            ssid,
            ip,
            rssi_dbm: None,
            usb_ip,
        }
    }

    fn profiles(&self) -> Vec<WifiProfile> {
        self.wifi_profiles.clone()
    }

    fn add_profile(&mut self, profile: WifiProfile) -> Result<()> {
        self.wifi_profiles.retain(|p| p.ssid != profile.ssid);
        self.wifi_profiles.push(profile);
        self.wifi_profiles.sort_by(|a, b| b.priority.cmp(&a.priority));
        save_wifi_profiles(&self.data_dir, &self.wifi_profiles)?;
        let _ = Command::new("wpa_cli").args(["-i", "wlan0", "reconfigure"]).status();
        Ok(())
    }

    fn remove_profile(&mut self, ssid: &str) -> Result<()> {
        self.wifi_profiles.retain(|p| p.ssid != ssid);
        save_wifi_profiles(&self.data_dir, &self.wifi_profiles)?;
        let _ = Command::new("wpa_cli").args(["-i", "wlan0", "reconfigure"]).status();
        Ok(())
    }

    fn set_enabled(&mut self, enabled: bool) -> Result<()> {
        self.wifi_enabled = enabled;
        let state = if enabled { "up" } else { "down" };
        let _ = Command::new("ip").args(["link", "set", "wlan0", state]).status();
        Ok(())
    }
}

impl AudioBackend for LinuxHal {
    fn play_chime(&mut self, kind: ChimeKind) -> Result<()> {
        if self.muted {
            return Ok(());
        }
        let (freq, dur, name) = match kind {
            ChimeKind::Tap => (880, 45, "tap"),
            ChimeKind::Notify => (1046, 140, "notify"),
            ChimeKind::Success => (1318, 220, "success"),
            ChimeKind::Alert => (660, 260, "alert"),
            ChimeKind::Error => (330, 300, "error"),
            ChimeKind::Wake => (587, 90, "wake"),
        };
        let id = self.next_audio_id;
        self.next_audio_id += 1;
        self.audio_events.push_back(AudioEvent {
            id,
            kind: name.to_string(),
            freq_hz: freq,
            duration_ms: dur,
            timestamp_ms: now_epoch_ms(),
        });
        spawn_tone_aplay(freq, dur);
        Ok(())
    }

    fn play_tone(&mut self, freq_hz: u32, duration_ms: u32) -> Result<()> {
        if self.muted {
            return Ok(());
        }
        let freq = freq_hz.clamp(80, 8000);
        let dur = duration_ms.clamp(20, 2000);
        let id = self.next_audio_id;
        self.next_audio_id += 1;
        self.audio_events.push_back(AudioEvent {
            id,
            kind: "tone".to_string(),
            freq_hz: freq,
            duration_ms: dur,
            timestamp_ms: now_epoch_ms(),
        });
        spawn_tone_aplay(freq, dur);
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    fn is_muted(&self) -> bool {
        self.muted
    }
}

impl ImuBackend for LinuxHal {
    fn sample(&self) -> ImuSample {
        // v2 hook: wire MPU-9150 sysfs / iio reader here.
        ImuSample::default()
    }
}

impl ProximityWinkBackend for LinuxHal {
    fn ambient_lux(&self) -> f32 {
        // v2 hook: wire LTR-506 light sensor here.
        read_first_number(&["/sys/bus/iio/devices/iio:device0/in_illuminance_raw"])
            .unwrap_or(200.0)
    }

    fn take_wink_event(&mut self) -> bool {
        false
    }
}

impl MicBackend for LinuxHal {
    fn is_supported(&self) -> bool {
        false
    }
}

impl CameraBackend for LinuxHal {
    fn is_supported(&self) -> bool {
        false
    }

    fn capture_placeholder(&mut self, save_path: &str) -> Result<String> {
        Ok(save_path.to_string())
    }
}

impl BluetoothBackend for LinuxHal {
    fn bt_status(&self) -> BtStatus {
        BtStatus {
            supported: false,
            enabled: false,
            connected_device: None,
        }
    }
}

impl HardwareHal for LinuxHal {
    fn mode_name(&self) -> &'static str {
        "hardware"
    }

    fn drain_audio_events(&mut self) -> Vec<AudioEvent> {
        self.audio_events.drain(..).collect()
    }

    fn snapshot_png(&self) -> Result<Vec<u8>> {
        framebuffer_to_png(&self.last_rgba)
    }
}
