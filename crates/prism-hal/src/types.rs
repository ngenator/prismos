use serde::{Deserialize, Serialize};

pub const DISPLAY_WIDTH: usize = 640;
pub const DISPLAY_HEIGHT: usize = 360;
pub const FRAMEBUFFER_RGBA_LEN: usize = DISPLAY_WIDTH * DISPLAY_HEIGHT * 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gesture {
    Tap,
    DoubleTap,
    TwoFingerTap,
    SwipeForward,
    SwipeBackward,
    SwipeDown,
    LongPress,
    CameraPress,
    PowerPress,
}

impl Gesture {
    pub fn as_str(&self) -> &'static str {
        match self {
            Gesture::Tap => "tap",
            Gesture::DoubleTap => "double_tap",
            Gesture::TwoFingerTap => "two_finger_tap",
            Gesture::SwipeForward => "swipe_forward",
            Gesture::SwipeBackward => "swipe_backward",
            Gesture::SwipeDown => "swipe_down",
            Gesture::LongPress => "long_press",
            Gesture::CameraPress => "camera_press",
            Gesture::PowerPress => "power_press",
        }
    }

    pub fn parse_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "tap" | "select" | "enter" => Some(Gesture::Tap),
            "double_tap" | "doubletap" => Some(Gesture::DoubleTap),
            "two_finger_tap" | "twofinger" | "mute" => Some(Gesture::TwoFingerTap),
            "swipe_forward" | "swipe_right" | "right" | "forward" | "next" => {
                Some(Gesture::SwipeForward)
            }
            "swipe_backward" | "swipe_left" | "left" | "backward" | "prev" => {
                Some(Gesture::SwipeBackward)
            }
            "swipe_down" | "down" | "back" | "dismiss" => Some(Gesture::SwipeDown),
            "long_press" | "longpress" | "hold" => Some(Gesture::LongPress),
            "camera_press" | "camera" => Some(Gesture::CameraPress),
            "power_press" | "power" => Some(Gesture::PowerPress),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Telemetry {
    pub battery_pct: u8,
    pub charging: bool,
    pub temp_c: f32,
    pub cpu_freq_mhz: u32,
    pub throttled: bool,
    pub ram_used_mb: u32,
    pub ram_total_mb: u32,
    pub uptime_secs: u64,
    pub hardware_rev: String,
    pub kernel_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WifiProfile {
    pub ssid: String,
    #[serde(default)]
    pub psk: String,
    #[serde(default = "default_priority")]
    pub priority: i32,
}

fn default_priority() -> i32 {
    10
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WifiStatus {
    pub enabled: bool,
    pub connected: bool,
    pub ssid: Option<String>,
    pub ip: Option<String>,
    pub rssi_dbm: Option<i32>,
    pub usb_ip: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChimeKind {
    Tap,
    Notify,
    Success,
    Alert,
    Error,
    Wake,
}

impl ChimeKind {
    pub fn parse_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "tap" => ChimeKind::Tap,
            "notify" | "ping" => ChimeKind::Notify,
            "success" | "done" | "timer" => ChimeKind::Success,
            "alert" | "warn" => ChimeKind::Alert,
            "error" | "fail" => ChimeKind::Error,
            "wake" => ChimeKind::Wake,
            _ => ChimeKind::Tap,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioEvent {
    pub id: u64,
    pub kind: String,
    pub freq_hz: u32,
    pub duration_ms: u32,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct ImuSample {
    pub pitch_deg: f32,
    pub roll_deg: f32,
    pub yaw_deg: f32,
    pub tilt_wake: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BtStatus {
    pub supported: bool,
    pub enabled: bool,
    pub connected_device: Option<String>,
}
