use prism_gfx::ScreenSpec;
use prism_hal::{ChimeKind, ImuSample, Telemetry, WifiStatus};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppManifest {
    pub id: String,
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_entry")]
    pub entry: String,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub background_tick_ms: Option<u64>,
    #[serde(default)]
    pub camera_hook: bool,
}

fn default_version() -> String {
    "0.1.0".to_string()
}
fn default_entry() -> String {
    "main.lua".to_string()
}
fn default_icon() -> String {
    "code".to_string()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AppHealth {
    Ok,
    Crashed { message: String, traceback: String },
    Hung { message: String },
    Disabled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub icon: String,
    pub enabled: bool,
    pub camera_hook: bool,
    pub health: AppHealth,
    pub source_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveCard {
    pub card_id: String,
    pub source: String,
    pub title: String,
    pub spec: ScreenSpec,
    pub pinned: bool,
    pub updated_ms: u64,
}

#[derive(Debug, Clone)]
pub enum SdkEffect {
    PublishCard(LiveCard),
    RemoveCard { card_id: String },
    Notify { title: String, body: String },
    Toast { message: String },
    Chime(ChimeKind),
    Tone { freq_hz: u32, duration_ms: u32 },
    ExitApp { app_id: String },
    Log {
        level: String,
        source: String,
        message: String,
    },
    RenderOverride {
        source: String,
        spec: ScreenSpec,
    },
}

/// Snapshot of read-only HAL state passed into Lua calls so VMs stay thread-safe and lock-light.
#[derive(Debug, Clone)]
pub struct HalSnapshot {
    pub telemetry: Telemetry,
    pub wifi: WifiStatus,
    pub imu: ImuSample,
    pub ambient_lux: f32,
    pub epoch_ms: u64,
    pub clock_str: String,
}

impl Default for HalSnapshot {
    fn default() -> Self {
        Self {
            telemetry: Telemetry {
                battery_pct: 80,
                charging: false,
                temp_c: 36.0,
                cpu_freq_mhz: 1200,
                throttled: false,
                ram_used_mb: 32,
                ram_total_mb: 1024,
                uptime_secs: 0,
                hardware_rev: "unknown".into(),
                kernel_version: "3.4.94".into(),
            },
            wifi: WifiStatus {
                enabled: false,
                connected: false,
                ssid: None,
                ip: None,
                rssi_dbm: None,
                usb_ip: None,
            },
            imu: ImuSample::default(),
            ambient_lux: 200.0,
            epoch_ms: 0,
            clock_str: "12:00".into(),
        }
    }
}

#[derive(Clone, Default)]
pub struct EffectQueue(pub Arc<Mutex<VecDeque<SdkEffect>>>);

impl EffectQueue {
    pub fn push(&self, eff: SdkEffect) {
        if let Ok(mut q) = self.0.lock() {
            q.push_back(eff);
            while q.len() > 256 {
                q.pop_front();
            }
        }
    }

    pub fn drain(&self) -> Vec<SdkEffect> {
        if let Ok(mut q) = self.0.lock() {
            q.drain(..).collect()
        } else {
            Vec::new()
        }
    }
}
