use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const SURFACE: Self = Self::rgb(14, 20, 28);
    pub const SURFACE_HI: Self = Self::rgb(26, 36, 48);
    pub const BORDER: Self = Self::rgb(48, 66, 86);
    pub const WHITE: Self = Self::rgb(245, 249, 255);
    pub const MUTED: Self = Self::rgb(142, 160, 178);
    pub const CYAN: Self = Self::rgb(56, 214, 245);
    pub const AMBER: Self = Self::rgb(255, 184, 64);
    pub const GREEN: Self = Self::rgb(78, 224, 148);
    pub const RED: Self = Self::rgb(255, 92, 102);

    pub fn parse_name_or_hex(s: &str) -> Self {
        let t = s.trim();
        match t.to_ascii_lowercase().as_str() {
            "black" | "bg" => Self::BLACK,
            "surface" | "card" => Self::SURFACE,
            "surface_hi" | "highlight" => Self::SURFACE_HI,
            "border" | "line" => Self::BORDER,
            "white" | "fg" | "text" => Self::WHITE,
            "muted" | "dim" | "gray" | "grey" => Self::MUTED,
            "cyan" | "accent" | "blue" => Self::CYAN,
            "amber" | "yellow" | "warn" => Self::AMBER,
            "green" | "ok" | "success" => Self::GREEN,
            "red" | "error" | "danger" => Self::RED,
            _ => {
                let hex = t.strip_prefix('#').unwrap_or(t);
                if hex.len() == 6 {
                    let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(255);
                    let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(255);
                    let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(255);
                    Self::rgb(r, g, b)
                } else if hex.len() == 8 {
                    let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(255);
                    let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(255);
                    let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(255);
                    let a = u8::from_str_radix(&hex[6..8], 16).unwrap_or(255);
                    Self::rgba(r, g, b, a)
                } else {
                    Self::WHITE
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusStrip {
    pub wifi_connected: bool,
    pub wifi_label: Option<String>,
    pub battery_pct: u8,
    pub charging: bool,
    pub temp_c: f32,
    pub throttled: bool,
    pub muted: bool,
    pub clock_short: String,
    pub fps_badge: Option<String>,
}

impl Default for StatusStrip {
    fn default() -> Self {
        Self {
            wifi_connected: false,
            wifi_label: None,
            battery_pct: 100,
            charging: false,
            temp_c: 35.0,
            throttled: false,
            muted: false,
            clock_short: "12:00".to_string(),
            fps_badge: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListItem {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub badge: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiBlock {
    Heading {
        text: String,
        #[serde(default)]
        color: Option<String>,
    },
    Text {
        text: String,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        size: Option<f32>,
    },
    Metric {
        label: String,
        value: String,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default)]
        accent: Option<String>,
    },
    Progress {
        label: Option<String>,
        value: f32,
        #[serde(default)]
        accent: Option<String>,
    },
    List {
        items: Vec<ListItem>,
        #[serde(default)]
        selected: usize,
    },
    Divider,
    Spacer {
        #[serde(default = "default_spacer")]
        height: i32,
    },
}

fn default_spacer() -> i32 {
    8
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum DrawCmd {
    Clear {
        #[serde(default)]
        color: Option<String>,
    },
    Rect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        color: String,
        #[serde(default = "default_true")]
        fill: bool,
    },
    RoundRect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: i32,
        color: String,
        #[serde(default = "default_true")]
        fill: bool,
    },
    Line {
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        color: String,
        #[serde(default = "default_one")]
        thickness: i32,
    },
    Circle {
        cx: i32,
        cy: i32,
        r: i32,
        color: String,
        #[serde(default = "default_true")]
        fill: bool,
    },
    Text {
        x: i32,
        y: i32,
        text: String,
        #[serde(default = "default_font_size")]
        size: f32,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        mono: bool,
    },
    Icon {
        name: String,
        x: i32,
        y: i32,
        #[serde(default = "default_icon_size")]
        size: i32,
        #[serde(default)]
        color: Option<String>,
    },
    ProgressBar {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        value: f32,
        #[serde(default)]
        color: Option<String>,
    },
    /// Base64-encoded PNG bitmap or raw RGBA bitmap rendered at (x, y).
    Bitmap {
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        rgba_b64: String,
    },
}

fn default_true() -> bool {
    true
}
fn default_one() -> i32 {
    1
}
fn default_font_size() -> f32 {
    20.0
}
fn default_icon_size() -> i32 {
    20
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScreenSpec {
    Card {
        title: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        subtitle: Option<String>,
        #[serde(default)]
        footer: Option<String>,
        #[serde(default)]
        accent: Option<String>,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        progress: Option<f32>,
    },
    Metric {
        title: String,
        value: String,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default)]
        subtitle: Option<String>,
        #[serde(default)]
        footer: Option<String>,
        #[serde(default)]
        accent: Option<String>,
        #[serde(default)]
        progress: Option<f32>,
        #[serde(default)]
        sparkline: Vec<f32>,
    },
    List {
        title: String,
        items: Vec<ListItem>,
        #[serde(default)]
        selected: usize,
        #[serde(default)]
        footer: Option<String>,
        #[serde(default)]
        accent: Option<String>,
    },
    Split {
        title: String,
        left: Box<ScreenSpec>,
        right: Box<ScreenSpec>,
        #[serde(default)]
        footer: Option<String>,
    },
    Composite {
        #[serde(default)]
        title: Option<String>,
        blocks: Vec<UiBlock>,
        #[serde(default)]
        footer: Option<String>,
        #[serde(default)]
        accent: Option<String>,
    },
    Canvas {
        commands: Vec<DrawCmd>,
        #[serde(default)]
        show_status: bool,
        #[serde(default)]
        footer: Option<String>,
    },
}
