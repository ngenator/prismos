use crate::auth::TokenStore;
use crate::logs::LogHub;
use anyhow::Result;
use chrono::Local;
use prism_gfx::{render_screen, Canvas, FontAtlas, ListItem, ScreenSpec, StatusStrip};
use prism_hal::{
    now_epoch_ms, AudioEvent, ChimeKind, Gesture, HardwareHal, ImuSample, Telemetry, WifiProfile,
    WifiStatus,
};
use prism_sdk::{AppHealth, AppSummary, HalSnapshot, LiveCard, LuaRuntime, SdkEffect};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationItem {
    pub id: u64,
    pub title: String,
    pub body: String,
    pub source: String,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemSettings {
    pub brightness: u8,
    pub sleep_timeout_secs: u64,
    pub camera_binding: String, // "screenshot" | "app:<id>"
    pub byo_endpoint: String,
    pub muted: bool,
    pub tilt_to_wake: bool,
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self {
            brightness: 80,
            sleep_timeout_secs: 25,
            camera_binding: "screenshot".to_string(),
            byo_endpoint: String::new(),
            muted: false,
            tilt_to_wake: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveView {
    Timeline { index: usize },
    Launcher { selected: usize },
    Settings { selected: usize },
    Inbox { selected: usize },
    AppsManager { selected: usize },
    WifiMenu { selected: usize },
    PairingMenu,
    SystemInfo,
    App { app_id: String },
    IpcOverride { source: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineStatus {
    pub mode: String,
    pub view: String,
    pub display_on: bool,
    pub brightness: u8,
    pub target_fps: u32,
    pub muted: bool,
    pub telemetry: Telemetry,
    pub wifi: WifiStatus,
    pub imu: ImuSample,
    pub ambient_lux: f32,
    pub apps_count: usize,
    pub cards_count: usize,
    pub notifications_count: usize,
    pub pairing_active: bool,
    pub pairing_pin: Option<String>,
    pub settings: SystemSettings,
}

pub struct PrismEngine {
    pub hal: Box<dyn HardwareHal>,
    pub lua: LuaRuntime,
    pub tokens: TokenStore,
    pub logs: LogHub,
    pub data_dir: PathBuf,
    pub settings: SystemSettings,
    pub cards: Vec<LiveCard>,
    pub notifications: VecDeque<NotificationItem>,
    next_notif_id: u64,
    pub view: ActiveView,
    pub ipc_screen: Option<ScreenSpec>,
    canvas: Canvas,
    atlas: FontAtlas,
    last_activity: Instant,
    toast: Option<(String, Instant)>,
    low_bat_warned: bool,
    last_tick: Instant,
    pub sim_mode: bool,
    pending_ipc_events: Vec<(String, Value)>,
}

impl PrismEngine {
    pub fn new(
        hal: Box<dyn HardwareHal>,
        apps_dir: PathBuf,
        data_dir: PathBuf,
        sim_mode: bool,
    ) -> Self {
        let _ = fs::create_dir_all(&data_dir);
        let settings = load_settings(&data_dir, sim_mode);
        let logs = LogHub::new();
        let tokens = TokenStore::load(&data_dir);
        let mut lua = LuaRuntime::new(apps_dir, data_dir.join("app-storage"));
        let loaded = lua.scan_and_load_all();
        logs.push("info", "core", format!("PrismOS booted ({loaded} Lua apps discovered)"));

        let mut engine = Self {
            hal,
            lua,
            tokens,
            logs,
            data_dir,
            settings,
            cards: Vec::new(),
            notifications: VecDeque::new(),
            next_notif_id: 1,
            view: ActiveView::Timeline { index: 0 },
            ipc_screen: None,
            canvas: Canvas::new(),
            atlas: FontAtlas::new(),
            last_activity: Instant::now(),
            toast: None,
            low_bat_warned: false,
            last_tick: Instant::now(),
            sim_mode,
            pending_ipc_events: Vec::new(),
        };
        let _ = engine.hal.set_brightness(engine.settings.brightness);
        engine.hal.set_muted(engine.settings.muted);
        engine.sync_hal_snapshot();
        engine.drain_sdk_effects();
        engine.render_frame();
        engine
    }

    pub fn take_ipc_events(&mut self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.pending_ipc_events)
    }

    pub fn save_settings(&self) {
        let path = self.data_dir.join("settings.json");
        if let Ok(json) = serde_json::to_string_pretty(&self.settings) {
            let _ = fs::write(path, json);
        }
    }

    pub fn show_toast(&mut self, msg: impl Into<String>, secs: u64) {
        self.toast = Some((msg.into(), Instant::now() + std::time::Duration::from_secs(secs)));
    }

    pub fn wake(&mut self) {
        self.last_activity = Instant::now();
        if !self.hal.is_on() {
            let _ = self.hal.set_power(true);
            let _ = self.hal.play_chime(ChimeKind::Wake);
            self.logs.push("info", "power", "display woken");
        }
    }

    pub fn sleep(&mut self) {
        if self.hal.is_on() {
            let _ = self.hal.set_power(false);
            self.logs.push("info", "power", "display sleep");
        }
    }

    /// Dynamic thermal & idle FPS scaling: 30 -> 10 (throttled) -> 1 (idle clock) -> 0 (sleep).
    pub fn target_fps(&self) -> u32 {
        if !self.hal.is_on() {
            return 0;
        }
        let tel = self.hal.telemetry();
        if tel.throttled {
            return 10;
        }
        if matches!(self.view, ActiveView::Timeline { index: 0 })
            && self.last_activity.elapsed().as_secs() > 8
        {
            return 1;
        }
        30
    }

    pub fn sync_hal_snapshot(&self) {
        let clock_str = Local::now().format("%H:%M").to_string();
        let snap = HalSnapshot {
            telemetry: self.hal.telemetry(),
            wifi: self.hal.wifi_status(),
            imu: self.hal.sample(),
            ambient_lux: self.hal.ambient_lux(),
            epoch_ms: now_epoch_ms(),
            clock_str,
        };
        self.lua.update_hal(snap);
    }

    pub fn step(&mut self) -> Vec<AudioEvent> {
        let dt_ms = self.last_tick.elapsed().as_millis().min(2000) as u64;
        self.last_tick = Instant::now();

        self.sync_hal_snapshot();

        // Check wink & tilt-to-wake v2 sensor hooks.
        if self.hal.take_wink_event() {
            self.logs.push("info", "sensor", "wink event triggered camera hook");
            self.handle_camera_button();
        }
        if !self.hal.is_on() && self.settings.tilt_to_wake && self.hal.sample().tilt_wake {
            self.wake();
        }

        // Poll HAL gestures.
        let gestures = self.hal.poll_gestures();
        for g in gestures {
            self.handle_gesture(g);
        }

        // Tick Lua apps & drain effects from Lua + IPC.
        self.lua.tick_all(dt_ms);
        self.drain_sdk_effects();

        // Clear expired toast.
        if let Some((_, exp)) = &self.toast {
            if Instant::now() >= *exp {
                self.toast = None;
            }
        }

        // Low battery warning toast (once per discharge).
        let tel = self.hal.telemetry();
        if tel.battery_pct <= 15 && !tel.charging && !self.low_bat_warned {
            self.low_bat_warned = true;
            self.show_toast(format!("Low battery ({}%)", tel.battery_pct), 4);
            let _ = self.hal.play_chime(ChimeKind::Alert);
        } else if tel.battery_pct > 20 || tel.charging {
            self.low_bat_warned = false;
        }

        // Auto-sleep after inactivity timeout (0 disables auto-sleep).
        if self.settings.sleep_timeout_secs > 0
            && self.hal.is_on()
            && self.tokens.active_pin_if_valid().is_none()
            && self.last_activity.elapsed().as_secs() >= self.settings.sleep_timeout_secs
        {
            self.sleep();
        }

        if self.hal.is_on() {
            self.render_frame();
        }

        self.hal.drain_audio_events()
    }

    pub fn drain_sdk_effects(&mut self) {
        let effects = self.lua.effects.drain();
        for eff in effects {
            match eff {
                SdkEffect::PublishCard(card) => {
                    self.upsert_card(card);
                }
                SdkEffect::RemoveCard { card_id } => {
                    self.cards.retain(|c| c.card_id != card_id);
                }
                SdkEffect::Notify { title, body } => {
                    self.push_notification(title, body, "sdk".into());
                }
                SdkEffect::Toast { message } => {
                    self.show_toast(message, 3);
                }
                SdkEffect::Chime(k) => {
                    let _ = self.hal.play_chime(k);
                }
                SdkEffect::Tone {
                    freq_hz,
                    duration_ms,
                } => {
                    let _ = self.hal.play_tone(freq_hz, duration_ms);
                }
                SdkEffect::ExitApp { app_id } => {
                    if let ActiveView::App { app_id: cur } = &self.view {
                        if cur == &app_id {
                            self.view = ActiveView::Timeline { index: 0 };
                        }
                    }
                }
                SdkEffect::Log {
                    level,
                    source,
                    message,
                } => {
                    self.logs.push(&level, &source, message);
                }
                SdkEffect::RenderOverride { source, spec } => {
                    self.ipc_screen = Some(spec);
                    self.view = ActiveView::IpcOverride { source };
                    self.wake();
                }
            }
        }
    }

    pub fn upsert_card(&mut self, card: LiveCard) {
        if let Some(existing) = self.cards.iter_mut().find(|c| c.card_id == card.card_id) {
            *existing = card;
        } else {
            self.cards.push(card);
            while self.cards.len() > 24 {
                self.cards.remove(0);
            }
        }
    }

    pub fn remove_card(&mut self, card_id: &str) -> bool {
        let before = self.cards.len();
        self.cards.retain(|c| c.card_id != card_id);
        before != self.cards.len()
    }

    pub fn push_notification(&mut self, title: String, body: String, source: String) -> NotificationItem {
        let item = NotificationItem {
            id: self.next_notif_id,
            title: title.clone(),
            body: body.clone(),
            source,
            timestamp_ms: now_epoch_ms(),
        };
        self.next_notif_id += 1;
        self.notifications.push_front(item.clone());
        while self.notifications.len() > 30 {
            self.notifications.pop_back();
        }
        self.wake();
        let _ = self.hal.play_chime(ChimeKind::Notify);
        self.show_toast(format!("{title}: {body}"), 3);
        self.logs.push("info", "notify", format!("{title} — {body}"));
        item
    }

    pub fn launch_app(&mut self, app_id: &str) {
        self.wake();
        self.view = ActiveView::App {
            app_id: app_id.to_string(),
        };
        self.logs.push("info", "core", format!("launched app '{app_id}'"));
    }

    pub fn handle_camera_button(&mut self) {
        self.wake();
        let binding = self.settings.camera_binding.clone();
        self.pending_ipc_events.push((
            "camera_button".into(),
            serde_json::json!({ "binding": binding }),
        ));
        if let Some(app_id) = binding.strip_prefix("app:") {
            if self.lua.dispatch_camera_button(Some(app_id)) {
                return;
            }
        }
        if self.lua.dispatch_camera_button(None) {
            return;
        }
        // Default: capture HUD screenshot snapshot into data_dir/captures/
        let dir = self.data_dir.join("captures");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join(format!("hud-{}.png", now_epoch_ms()));
        if let Ok(png) = self.hal.snapshot_png() {
            let _ = fs::write(&path, png);
            let _ = self.hal.capture_placeholder(&path.display().to_string());
        }
        let _ = self.hal.play_chime(ChimeKind::Success);
        self.show_toast("Captured HUD snapshot", 2);
        self.logs.push("info", "camera", format!("captured {}", path.display()));
    }

    pub fn handle_gesture(&mut self, gesture: Gesture) {
        // Power button always toggles sleep/wake.
        if gesture == Gesture::PowerPress {
            if self.hal.is_on() {
                self.sleep();
            } else {
                self.wake();
            }
            return;
        }

        // Two-finger tap: quick mute toggle (or wake if asleep).
        if gesture == Gesture::TwoFingerTap {
            self.wake();
            self.settings.muted = !self.settings.muted;
            self.hal.set_muted(self.settings.muted);
            self.save_settings();
            self.show_toast(
                if self.settings.muted {
                    "Audio muted"
                } else {
                    "Audio unmuted"
                },
                2,
            );
            return;
        }

        // Camera button invokes customizable SDK hook.
        if gesture == Gesture::CameraPress {
            self.handle_camera_button();
            return;
        }

        // If display is asleep, any gesture wakes it first.
        if !self.hal.is_on() {
            self.wake();
            return;
        }

        self.last_activity = Instant::now();
        self.pending_ipc_events.push((
            "gesture".into(),
            serde_json::json!({ "gesture": gesture.as_str() }),
        ));

        // Dismiss pairing PIN overlay on swipe down.
        if self.tokens.active_pin_if_valid().is_some() && gesture == Gesture::SwipeDown {
            self.tokens.active_pin = None;
            self.show_toast("Pairing cancelled", 2);
            return;
        }

        let current_view = self.view.clone();
        match current_view {
            ActiveView::App { app_id } => {
                // If the app crashed or hung, Tap reloads it and SwipeDown goes Home!
                if let Some(summary) = self.lua.app_summary(&app_id) {
                    if !matches!(summary.health, AppHealth::Ok) {
                        match gesture {
                            Gesture::Tap => {
                                if self.lua.reload_app(&app_id).is_ok() {
                                    self.show_toast(format!("Reloaded {app_id}"), 2);
                                    let _ = self.hal.play_chime(ChimeKind::Success);
                                }
                            }
                            Gesture::SwipeDown => {
                                self.view = ActiveView::Timeline { index: 0 };
                            }
                            _ => {}
                        }
                        return;
                    }
                }
                let handled = self.lua.dispatch_gesture(&app_id, gesture.as_str());
                if !handled && gesture == Gesture::SwipeDown {
                    self.view = ActiveView::Timeline { index: 0 };
                    let _ = self.hal.play_chime(ChimeKind::Tap);
                }
            }
            ActiveView::IpcOverride { .. } => {
                if gesture == Gesture::SwipeDown {
                    self.ipc_screen = None;
                    self.view = ActiveView::Timeline { index: 0 };
                }
            }
            ActiveView::Timeline { index } => {
                let total = self.timeline_len();
                match gesture {
                    Gesture::SwipeForward => {
                        let next = if total > 0 { (index + 1) % total } else { 0 };
                        self.view = ActiveView::Timeline { index: next };
                        let _ = self.hal.play_chime(ChimeKind::Tap);
                    }
                    Gesture::SwipeBackward => {
                        let prev = if index == 0 {
                            total.saturating_sub(1)
                        } else {
                            index - 1
                        };
                        self.view = ActiveView::Timeline { index: prev };
                        let _ = self.hal.play_chime(ChimeKind::Tap);
                    }
                    Gesture::Tap => {
                        let _ = self.hal.play_chime(ChimeKind::Tap);
                        if index == 0 {
                            self.view = ActiveView::Launcher { selected: 0 };
                        } else if index == 1 && !self.notifications.is_empty() {
                            self.view = ActiveView::Inbox { selected: 0 };
                        }
                    }
                    Gesture::SwipeDown => {
                        if index == 0 {
                            self.sleep();
                        } else {
                            self.view = ActiveView::Timeline { index: 0 };
                        }
                    }
                    _ => {}
                }
            }
            ActiveView::Launcher { selected } => {
                let items = self.launcher_items();
                let len = items.len().max(1);
                match gesture {
                    Gesture::SwipeForward => {
                        self.view = ActiveView::Launcher {
                            selected: (selected + 1) % len,
                        };
                        let _ = self.hal.play_chime(ChimeKind::Tap);
                    }
                    Gesture::SwipeBackward => {
                        self.view = ActiveView::Launcher {
                            selected: if selected == 0 { len - 1 } else { selected - 1 },
                        };
                        let _ = self.hal.play_chime(ChimeKind::Tap);
                    }
                    Gesture::Tap => {
                        let _ = self.hal.play_chime(ChimeKind::Tap);
                        if let Some(item) = items.get(selected) {
                            match item.id.as_str() {
                                "inbox" => self.view = ActiveView::Inbox { selected: 0 },
                                "settings" => self.view = ActiveView::Settings { selected: 0 },
                                id if id.starts_with("app:") => {
                                    self.launch_app(&id[4..]);
                                }
                                _ => {}
                            }
                        }
                    }
                    Gesture::SwipeDown => {
                        self.view = ActiveView::Timeline { index: 0 };
                    }
                    _ => {}
                }
            }
            ActiveView::Inbox { selected } => {
                let len = self.notifications.len().max(1);
                match gesture {
                    Gesture::SwipeForward => {
                        self.view = ActiveView::Inbox {
                            selected: (selected + 1) % len,
                        };
                    }
                    Gesture::SwipeBackward => {
                        self.view = ActiveView::Inbox {
                            selected: if selected == 0 { len - 1 } else { selected - 1 },
                        };
                    }
                    Gesture::LongPress => {
                        if selected < self.notifications.len() {
                            self.notifications.remove(selected);
                            self.show_toast("Notification dismissed", 2);
                        }
                    }
                    Gesture::SwipeDown => {
                        self.view = ActiveView::Timeline { index: 0 };
                    }
                    _ => {}
                }
            }
            ActiveView::Settings { selected } => {
                let items = self.settings_items();
                let len = items.len().max(1);
                match gesture {
                    Gesture::SwipeForward => {
                        self.view = ActiveView::Settings {
                            selected: (selected + 1) % len,
                        };
                        let _ = self.hal.play_chime(ChimeKind::Tap);
                    }
                    Gesture::SwipeBackward => {
                        self.view = ActiveView::Settings {
                            selected: if selected == 0 { len - 1 } else { selected - 1 },
                        };
                        let _ = self.hal.play_chime(ChimeKind::Tap);
                    }
                    Gesture::Tap => {
                        let _ = self.hal.play_chime(ChimeKind::Tap);
                        if let Some(it) = items.get(selected) {
                            match it.id.as_str() {
                                "brightness" => {
                                    let next = match self.settings.brightness {
                                        0..=39 => 60,
                                        40..=69 => 80,
                                        70..=89 => 100,
                                        _ => 30,
                                    };
                                    self.settings.brightness = next;
                                    let _ = self.hal.set_brightness(next);
                                    self.save_settings();
                                }
                                "sleep" => {
                                    self.settings.sleep_timeout_secs =
                                        match self.settings.sleep_timeout_secs {
                                            15 => 25,
                                            25 => 60,
                                            60 => 0,
                                            _ => 15,
                                        };
                                    self.save_settings();
                                }
                                "wifi" => self.view = ActiveView::WifiMenu { selected: 0 },
                                "camera" => {
                                    self.settings.camera_binding =
                                        if self.settings.camera_binding == "screenshot" {
                                            "app:notes".into()
                                        } else {
                                            "screenshot".into()
                                        };
                                    self.save_settings();
                                }
                                "pairing" => {
                                    self.tokens.start_pairing("Wi-Fi Client".into());
                                    self.view = ActiveView::PairingMenu;
                                }
                                "apps" => self.view = ActiveView::AppsManager { selected: 0 },
                                "sysinfo" => self.view = ActiveView::SystemInfo,
                                _ => {}
                            }
                        }
                    }
                    Gesture::SwipeDown => {
                        self.view = ActiveView::Launcher { selected: 0 };
                    }
                    _ => {}
                }
            }
            ActiveView::AppsManager { selected } => {
                let apps = self.lua.list_apps();
                let len = apps.len().max(1);
                match gesture {
                    Gesture::SwipeForward => {
                        self.view = ActiveView::AppsManager {
                            selected: (selected + 1) % len,
                        };
                    }
                    Gesture::SwipeBackward => {
                        self.view = ActiveView::AppsManager {
                            selected: if selected == 0 { len - 1 } else { selected - 1 },
                        };
                    }
                    Gesture::Tap => {
                        if let Some(app) = apps.get(selected) {
                            let _ = self.lua.reload_app(&app.id);
                            self.show_toast(format!("Reloaded {}", app.name), 2);
                        }
                    }
                    Gesture::SwipeDown => {
                        self.view = ActiveView::Settings { selected: 0 };
                    }
                    _ => {}
                }
            }
            ActiveView::WifiMenu { selected } => {
                let profiles = self.hal.profiles();
                let len = profiles.len() + 1;
                match gesture {
                    Gesture::SwipeForward => {
                        self.view = ActiveView::WifiMenu {
                            selected: (selected + 1) % len,
                        };
                    }
                    Gesture::SwipeBackward => {
                        self.view = ActiveView::WifiMenu {
                            selected: if selected == 0 { len - 1 } else { selected - 1 },
                        };
                    }
                    Gesture::Tap if selected == 0 => {
                        let cur = self.hal.wifi_status().enabled;
                        let _ = self.hal.set_enabled(!cur);
                    }
                    Gesture::SwipeDown => {
                        self.view = ActiveView::Settings { selected: 0 };
                    }
                    _ => {}
                }
            }
            ActiveView::PairingMenu | ActiveView::SystemInfo => {
                if gesture == Gesture::SwipeDown || gesture == Gesture::Tap {
                    self.view = ActiveView::Settings { selected: 0 };
                }
            }
        }
    }

    pub fn timeline_len(&self) -> usize {
        // [0] Home Clock, optional [1] Inbox summary card, then live SDK/IPC cards.
        1 + usize::from(!self.notifications.is_empty()) + self.cards.len()
    }

    fn launcher_items(&self) -> Vec<ListItem> {
        let mut items = Vec::new();
        for app in self.lua.list_apps() {
            let badge = match app.health {
                AppHealth::Ok => "LUA".to_string(),
                AppHealth::Disabled => "OFF".to_string(),
                AppHealth::Crashed { .. } => "ERR".to_string(),
                AppHealth::Hung { .. } => "HANG".to_string(),
            };
            items.push(ListItem {
                id: format!("app:{}", app.id),
                label: app.name,
                detail: Some(app.version),
                icon: Some(app.icon),
                badge: Some(badge),
            });
        }
        items.push(ListItem {
            id: "inbox".into(),
            label: "Notification Inbox".into(),
            detail: None,
            icon: Some("bell".into()),
            badge: Some(format!("{}", self.notifications.len())),
        });
        items.push(ListItem {
            id: "settings".into(),
            label: "System Settings".into(),
            detail: None,
            icon: Some("settings".into()),
            badge: Some("OS".into()),
        });
        items
    }

    fn settings_items(&self) -> Vec<ListItem> {
        let wifi = self.hal.wifi_status();
        let sleep_label = if self.settings.sleep_timeout_secs == 0 {
            "Never".to_string()
        } else {
            format!("{}s", self.settings.sleep_timeout_secs)
        };
        vec![
            ListItem {
                id: "brightness".into(),
                label: "Brightness".into(),
                detail: None,
                icon: Some("clock".into()),
                badge: Some(format!("{}%", self.settings.brightness)),
            },
            ListItem {
                id: "sleep".into(),
                label: "Auto Sleep".into(),
                detail: None,
                icon: Some("clock".into()),
                badge: Some(sleep_label),
            },
            ListItem {
                id: "wifi".into(),
                label: "Wi-Fi".into(),
                detail: None,
                icon: Some("wifi".into()),
                badge: Some(if wifi.connected {
                    wifi.ssid.unwrap_or_else(|| "ON".into())
                } else {
                    "OFF".into()
                }),
            },
            ListItem {
                id: "camera".into(),
                label: "Camera Button Hook".into(),
                detail: None,
                icon: Some("camera".into()),
                badge: Some(self.settings.camera_binding.clone()),
            },
            ListItem {
                id: "pairing".into(),
                label: "Pair Wi-Fi Device".into(),
                detail: None,
                icon: Some("code".into()),
                badge: Some(format!("{} paired", self.tokens.list().len())),
            },
            ListItem {
                id: "apps".into(),
                label: "SDK App Manager".into(),
                detail: None,
                icon: Some("code".into()),
                badge: Some(format!("{} apps", self.lua.list_apps().len())),
            },
            ListItem {
                id: "sysinfo".into(),
                label: "System Info".into(),
                detail: None,
                icon: Some("settings".into()),
                badge: Some("XE".into()),
            },
        ]
    }

    fn build_screen_spec(&mut self) -> (ScreenSpec, Option<(usize, usize)>) {
        // Priority overlay: 6-digit Wi-Fi Pairing PIN
        if let Some(ch) = self.tokens.active_pin_if_valid() {
            return (
                ScreenSpec::Metric {
                    title: "PAIR NEW WI-FI CLIENT".into(),
                    value: ch.pin.clone(),
                    unit: None,
                    subtitle: Some(format!(
                        "Enter this 6-digit PIN in '{}' (swipe down to cancel)",
                        ch.label
                    )),
                    footer: Some("USB 172.16.42.1 is trusted automatically".into()),
                    accent: Some("amber".into()),
                    progress: None,
                    sparkline: vec![],
                },
                None,
            );
        }

        let current_view = self.view.clone();
        match current_view {
            ActiveView::Timeline { index } => {
                let total = self.timeline_len();
                let safe_idx = index.min(total.saturating_sub(1));
                if safe_idx == 0 {
                    let now = Local::now();
                    let time_str = now.format("%H:%M").to_string();
                    let date_str = now.format("%a, %b %e").to_string();
                    let active_cards = self.cards.len();
                    let notifs = self.notifications.len();
                    let sub = format!(
                        "{date_str}   •   {notifs} alerts   •   {active_cards} live cards"
                    );
                    (
                        ScreenSpec::Metric {
                            title: "PRISMOS HOME".into(),
                            value: time_str,
                            unit: None,
                            subtitle: Some(sub),
                            footer: Some("Tap: Apps & Settings   •   Swipe > Timeline".into()),
                            accent: Some("cyan".into()),
                            progress: None,
                            sparkline: vec![],
                        },
                        Some((0, total)),
                    )
                } else if safe_idx == 1 && !self.notifications.is_empty() {
                    let n = &self.notifications[0];
                    (
                        ScreenSpec::Card {
                            title: n.title.clone(),
                            body: n.body.clone(),
                            subtitle: Some(format!(
                                "INBOX ({})  •  {}",
                                self.notifications.len(),
                                n.source.to_ascii_uppercase()
                            )),
                            footer: Some("Tap: View all   •   Swipe down: Home".into()),
                            accent: Some("amber".into()),
                            icon: Some("bell".into()),
                            progress: None,
                        },
                        Some((safe_idx, total)),
                    )
                } else {
                    let card_idx = safe_idx - 1 - usize::from(!self.notifications.is_empty());
                    if let Some(card) = self.cards.get(card_idx) {
                        (card.spec.clone(), Some((safe_idx, total)))
                    } else {
                        (
                            ScreenSpec::Card {
                                title: "Timeline".into(),
                                body: "Card removed".into(),
                                subtitle: None,
                                footer: Some("Swipe down: Home".into()),
                                accent: None,
                                icon: None,
                                progress: None,
                            },
                            Some((0, 1)),
                        )
                    }
                }
            }
            ActiveView::Launcher { selected } => (
                ScreenSpec::List {
                    title: "Apps & Launcher".into(),
                    items: self.launcher_items(),
                    selected,
                    footer: Some("Swipe: Move   •   Tap: Open   •   Down: Home".into()),
                    accent: Some("cyan".into()),
                },
                None,
            ),
            ActiveView::Settings { selected } => (
                ScreenSpec::List {
                    title: "System Settings".into(),
                    items: self.settings_items(),
                    selected,
                    footer: Some("Tap: Change / Open   •   Down: Launcher".into()),
                    accent: Some("cyan".into()),
                },
                None,
            ),
            ActiveView::Inbox { selected } => {
                if let Some(n) = self.notifications.get(selected) {
                    (
                        ScreenSpec::Card {
                            title: n.title.clone(),
                            body: n.body.clone(),
                            subtitle: Some(format!(
                                "Alert {} of {}  •  {}",
                                selected + 1,
                                self.notifications.len(),
                                n.source
                            )),
                            footer: Some("Swipe: Next/Prev   •   Hold: Dismiss   •   Down: Home".into()),
                            accent: Some("amber".into()),
                            icon: Some("bell".into()),
                            progress: None,
                        },
                        None,
                    )
                } else {
                    (
                        ScreenSpec::Card {
                            title: "Notification Inbox".into(),
                            body: "All clear. Push alerts from prismctl, companion UI, or Lua apps.".into(),
                            subtitle: Some("0 alerts".into()),
                            footer: Some("Swipe down: Home".into()),
                            accent: Some("green".into()),
                            icon: Some("bell".into()),
                            progress: None,
                        },
                        None,
                    )
                }
            }
            ActiveView::AppsManager { selected } => {
                let items: Vec<ListItem> = self
                    .lua
                    .list_apps()
                    .into_iter()
                    .map(|a| ListItem {
                        id: a.id,
                        label: a.name,
                        detail: Some(a.version),
                        icon: Some(a.icon),
                        badge: Some(match a.health {
                            AppHealth::Ok => "OK".into(),
                            AppHealth::Disabled => "OFF".into(),
                            AppHealth::Crashed { .. } => "CRASH".into(),
                            AppHealth::Hung { .. } => "HUNG".into(),
                        }),
                    })
                    .collect();
                (
                    ScreenSpec::List {
                        title: "SDK Apps (Tap to Reload)".into(),
                        items,
                        selected,
                        footer: Some("Tap: Hot-reload   •   Down: Settings".into()),
                        accent: Some("green".into()),
                    },
                    None,
                )
            }
            ActiveView::WifiMenu { selected } => {
                let status = self.hal.wifi_status();
                let mut items = vec![ListItem {
                    id: "toggle".into(),
                    label: "Wi-Fi Radio".into(),
                    detail: status.ip,
                    icon: Some("wifi".into()),
                    badge: Some(if status.enabled { "ON".into() } else { "OFF".into() }),
                }];
                for p in self.hal.profiles() {
                    items.push(ListItem {
                        id: p.ssid.clone(),
                        label: p.ssid,
                        detail: None,
                        icon: Some("wifi".into()),
                        badge: Some(format!("P{}", p.priority)),
                    });
                }
                (
                    ScreenSpec::List {
                        title: "Wi-Fi Networks".into(),
                        items,
                        selected,
                        footer: Some("Manage profiles via USB Companion or prismctl wifi".into()),
                        accent: Some("cyan".into()),
                    },
                    None,
                )
            }
            ActiveView::PairingMenu => (
                ScreenSpec::Card {
                    title: "Pairing Ready".into(),
                    body: "Open http://prismos.local:8080/companion or run `prismctl pair`.".into(),
                    subtitle: Some(format!("{} paired clients", self.tokens.list().len())),
                    footer: Some("Tap or Swipe down: Back".into()),
                    accent: Some("amber".into()),
                    icon: Some("code".into()),
                    progress: None,
                },
                None,
            ),
            ActiveView::SystemInfo => {
                let tel = self.hal.telemetry();
                let wifi = self.hal.wifi_status();
                let body = format!(
                    "HW: {}  |  Kernel: {}\nCPU: {} MHz ({:.1}C)  |  RAM: {}/{} MB\nUSB: {}  |  Wi-Fi: {}",
                    tel.hardware_rev,
                    tel.kernel_version,
                    tel.cpu_freq_mhz,
                    tel.temp_c,
                    tel.ram_used_mb,
                    tel.ram_total_mb,
                    wifi.usb_ip.unwrap_or_else(|| "n/a".into()),
                    wifi.ip.unwrap_or_else(|| "offline".into()),
                );
                (
                    ScreenSpec::Card {
                        title: "PrismOS System Info".into(),
                        body,
                        subtitle: Some(format!("v{}  •  Mode: {}", env!("CARGO_PKG_VERSION"), self.hal.mode_name())),
                        footer: Some("Tap or Swipe down: Back".into()),
                        accent: Some("cyan".into()),
                        icon: Some("settings".into()),
                        progress: None,
                    },
                    None,
                )
            }
            ActiveView::App { app_id } => match self.lua.render_app(&app_id) {
                Ok(spec) => (spec, None),
                Err(AppHealth::Crashed { message, traceback }) => (
                    ScreenSpec::Card {
                        title: format!("App Crashed: {app_id}"),
                        body: if traceback.is_empty() {
                            message
                        } else {
                            format!("{message}\n{traceback}")
                        },
                        subtitle: Some("CRASH RECOVERY".into()),
                        footer: Some("Tap: Reload app   •   Swipe down: Home".into()),
                        accent: Some("red".into()),
                        icon: Some("alert".into()),
                        progress: None,
                    },
                    None,
                ),
                Err(AppHealth::Hung { message }) => (
                    ScreenSpec::Card {
                        title: format!("App Hung: {app_id}"),
                        body: message,
                        subtitle: Some("EXECUTION BUDGET GUARD".into()),
                        footer: Some("Tap: Reload app   •   Swipe down: Home".into()),
                        accent: Some("amber".into()),
                        icon: Some("alert".into()),
                        progress: None,
                    },
                    None,
                ),
                Err(AppHealth::Disabled) => (
                    ScreenSpec::Card {
                        title: format!("{app_id} is Disabled"),
                        body: "Enable it from the Companion Portal or prismctl.".into(),
                        subtitle: None,
                        footer: Some("Swipe down: Home".into()),
                        accent: Some("muted".into()),
                        icon: Some("settings".into()),
                        progress: None,
                    },
                    None,
                ),
                Err(AppHealth::Ok) => (
                    ScreenSpec::Card {
                        title: app_id,
                        body: "Loading...".into(),
                        subtitle: None,
                        footer: None,
                        accent: None,
                        icon: None,
                        progress: None,
                    },
                    None,
                ),
            },
            ActiveView::IpcOverride { source } => (
                self.ipc_screen.clone().unwrap_or(ScreenSpec::Card {
                    title: source,
                    body: "IPC surface active".into(),
                    subtitle: None,
                    footer: Some("Swipe down: Home".into()),
                    accent: Some("cyan".into()),
                    icon: Some("code".into()),
                    progress: None,
                }),
                None,
            ),
        }
    }

    pub fn render_frame(&mut self) {
        let tel = self.hal.telemetry();
        let wifi = self.hal.wifi_status();
        let fps = self.target_fps();
        let status = StatusStrip {
            wifi_connected: wifi.connected,
            wifi_label: wifi.ssid,
            battery_pct: tel.battery_pct,
            charging: tel.charging,
            temp_c: tel.temp_c,
            throttled: tel.throttled,
            muted: self.hal.is_muted(),
            clock_short: Local::now().format("%H:%M").to_string(),
            fps_badge: if tel.throttled || fps <= 10 {
                Some(format!("{fps}fps"))
            } else {
                None
            },
        };
        let (spec, dots) = self.build_screen_spec();
        let toast_ref = self.toast.as_ref().map(|(m, _)| m.as_str());
        render_screen(
            &mut self.canvas,
            &mut self.atlas,
            &spec,
            &status,
            dots,
            toast_ref,
        );
        let _ = self.hal.present_rgba(&self.canvas.rgba);
    }

    pub fn status(&mut self) -> EngineStatus {
        let pin = self.tokens.active_pin_if_valid().map(|p| p.pin.clone());
        let view_name = match &self.view {
            ActiveView::Timeline { index } => format!("timeline:{index}"),
            ActiveView::Launcher { selected } => format!("launcher:{selected}"),
            ActiveView::Settings { selected } => format!("settings:{selected}"),
            ActiveView::Inbox { selected } => format!("inbox:{selected}"),
            ActiveView::AppsManager { selected } => format!("apps:{selected}"),
            ActiveView::WifiMenu { selected } => format!("wifi:{selected}"),
            ActiveView::PairingMenu => "pairing".into(),
            ActiveView::SystemInfo => "sysinfo".into(),
            ActiveView::App { app_id } => format!("app:{app_id}"),
            ActiveView::IpcOverride { source } => format!("ipc:{source}"),
        };
        EngineStatus {
            mode: self.hal.mode_name().into(),
            view: view_name,
            display_on: self.hal.is_on(),
            brightness: self.hal.brightness(),
            target_fps: self.target_fps(),
            muted: self.hal.is_muted(),
            telemetry: self.hal.telemetry(),
            wifi: self.hal.wifi_status(),
            imu: self.hal.sample(),
            ambient_lux: self.hal.ambient_lux(),
            apps_count: self.lua.list_apps().len(),
            cards_count: self.cards.len(),
            notifications_count: self.notifications.len(),
            pairing_active: pin.is_some(),
            pairing_pin: pin,
            settings: self.settings.clone(),
        }
    }

    pub fn list_apps(&self) -> Vec<AppSummary> {
        self.lua.list_apps()
    }

    pub fn add_wifi_profile(&mut self, profile: WifiProfile) -> Result<()> {
        self.hal.add_profile(profile)?;
        Ok(())
    }
}

fn load_settings(data_dir: &Path, sim_mode: bool) -> SystemSettings {
    fs::read_to_string(data_dir.join("settings.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| {
            let mut defaults = SystemSettings::default();
            if sim_mode {
                defaults.sleep_timeout_secs = 300;
            }
            defaults
        })
}
