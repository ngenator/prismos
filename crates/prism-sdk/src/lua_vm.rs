use crate::manifest::{AppHealth, AppManifest, AppSummary, EffectQueue, HalSnapshot, LiveCard, SdkEffect};
use anyhow::{Context, Result};
use mlua::{Function, HookTriggers, Lua, LuaSerdeExt, Table, Value, VmState};
use prism_gfx::ScreenSpec;
use prism_hal::ChimeKind;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CALL_TIMEOUT_MS: u64 = 500;
const MAX_CALL_INSTRUCTIONS: u64 = 4_000_000;

struct CallBudget {
    started: Instant,
    steps: u64,
    timed_out: bool,
}

impl CallBudget {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            steps: 0,
            timed_out: false,
        }
    }
}

struct LuaAppInstance {
    manifest: AppManifest,
    dir: PathBuf,
    storage_dir: PathBuf,
    lua: Option<Lua>,
    budget: Arc<Mutex<CallBudget>>,
    health: AppHealth,
    last_render: Option<ScreenSpec>,
}

impl LuaAppInstance {
    fn storage_file(&self) -> PathBuf {
        self.storage_dir.join(format!("{}.json", self.manifest.id))
    }

    fn reset_budget(&self) {
        if let Ok(mut b) = self.budget.lock() {
            b.started = Instant::now();
            b.steps = 0;
            b.timed_out = false;
        }
    }

    fn is_timed_out(&self) -> bool {
        self.budget.lock().map(|b| b.timed_out).unwrap_or(false)
    }

    fn record_err(&mut self, ctx: &str, err: mlua::Error) {
        let msg = err.to_string();
        if self.is_timed_out() || msg.contains("execution budget exceeded") {
            self.health = AppHealth::Hung {
                message: format!("{ctx}: app exceeded {CALL_TIMEOUT_MS}ms / instruction budget"),
            };
        } else {
            let (first, rest) = match msg.split_once('\n') {
                Some((a, b)) => (a.to_string(), b.to_string()),
                None => (msg.clone(), String::new()),
            };
            self.health = AppHealth::Crashed {
                message: format!("{ctx}: {first}"),
                traceback: rest,
            };
        }
    }
}

fn load_kv(path: &Path) -> BTreeMap<String, serde_json::Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_kv(path: &Path, map: &BTreeMap<String, serde_json::Value>) -> std::io::Result<()> {
    if let Some(p) = path.parent() {
        let _ = fs::create_dir_all(p);
    }
    fs::write(path, serde_json::to_string_pretty(map).unwrap_or_else(|_| "{}".into()))
}

fn build_lua_vm(
    manifest: &AppManifest,
    storage_file: PathBuf,
    effects: EffectQueue,
    hal_state: Arc<Mutex<HalSnapshot>>,
    budget: Arc<Mutex<CallBudget>>,
) -> Result<Lua> {
    // Trusted Developer Mode: full standard Lua 5.4 libraries enabled, no permission gates.
    let lua = Lua::new();

    // Soft hang/infinite-loop guard so a buggy loop shows a Recovery Card instead of wedging PrismOS.
    let budget_hook = budget.clone();
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(100_000),
        move |_lua, _debug| {
            if let Ok(mut b) = budget_hook.lock() {
                b.steps += 100_000;
                if b.steps >= MAX_CALL_INSTRUCTIONS
                    || b.started.elapsed() > Duration::from_millis(CALL_TIMEOUT_MS)
                {
                    b.timed_out = true;
                    return Err(mlua::Error::RuntimeError(
                        "execution budget exceeded (infinite loop guard)".to_string(),
                    ));
                }
            }
            Ok(VmState::Continue)
        },
    );

    let prism = lua.create_table()?;
    let app_id = manifest.id.clone();

    // prism.json
    let json_tbl = lua.create_table()?;
    json_tbl.set(
        "encode",
        lua.create_function(|lua, val: Value| {
            let j: serde_json::Value = lua.from_value(val)?;
            serde_json::to_string(&j).map_err(mlua::Error::external)
        })?,
    )?;
    json_tbl.set(
        "decode",
        lua.create_function(|lua, s: String| {
            let j: serde_json::Value = serde_json::from_str(&s).map_err(mlua::Error::external)?;
            lua.to_value(&j)
        })?,
    )?;
    prism.set("json", json_tbl)?;

    // prism.log
    let log_tbl = lua.create_table()?;
    for level in ["info", "warn", "error"] {
        let eff = effects.clone();
        let aid = app_id.clone();
        let lvl = level.to_string();
        log_tbl.set(
            level,
            lua.create_function(move |_, msg: String| {
                eff.push(SdkEffect::Log {
                    level: lvl.clone(),
                    source: format!("lua:{aid}"),
                    message: msg,
                });
                Ok(())
            })?,
        )?;
    }
    prism.set("log", log_tbl)?;

    // prism.audio
    let audio_tbl = lua.create_table()?;
    {
        let eff = effects.clone();
        audio_tbl.set(
            "chime",
            lua.create_function(move |_, kind: String| {
                eff.push(SdkEffect::Chime(ChimeKind::parse_name(&kind)));
                Ok(())
            })?,
        )?;
    }
    {
        let eff = effects.clone();
        audio_tbl.set(
            "tone",
            lua.create_function(move |_, (freq_hz, duration_ms): (u32, u32)| {
                eff.push(SdkEffect::Tone {
                    freq_hz,
                    duration_ms,
                });
                Ok(())
            })?,
        )?;
    }
    prism.set("audio", audio_tbl)?;

    // prism.system
    let sys_tbl = lua.create_table()?;
    {
        let eff = effects.clone();
        sys_tbl.set(
            "toast",
            lua.create_function(move |_, msg: String| {
                eff.push(SdkEffect::Toast { message: msg });
                Ok(())
            })?,
        )?;
    }
    {
        let eff = effects.clone();
        sys_tbl.set(
            "notify",
            lua.create_function(move |_, (title, body): (String, String)| {
                eff.push(SdkEffect::Notify { title, body });
                Ok(())
            })?,
        )?;
    }
    {
        let eff = effects.clone();
        let aid = app_id.clone();
        sys_tbl.set(
            "exit_app",
            lua.create_function(move |_, ()| {
                eff.push(SdkEffect::ExitApp {
                    app_id: aid.clone(),
                });
                Ok(())
            })?,
        )?;
    }
    prism.set("system", sys_tbl)?;

    // prism.hal
    let hal_tbl = lua.create_table()?;
    {
        let h = hal_state.clone();
        hal_tbl.set(
            "telemetry",
            lua.create_function(move |lua, ()| {
                let snap = h.lock().unwrap().telemetry.clone();
                lua.to_value(&snap)
            })?,
        )?;
    }
    {
        let h = hal_state.clone();
        hal_tbl.set(
            "wifi",
            lua.create_function(move |lua, ()| {
                let snap = h.lock().unwrap().wifi.clone();
                lua.to_value(&snap)
            })?,
        )?;
    }
    {
        let h = hal_state.clone();
        hal_tbl.set(
            "imu",
            lua.create_function(move |lua, ()| {
                let snap = h.lock().unwrap().imu;
                lua.to_value(&snap)
            })?,
        )?;
    }
    {
        let h = hal_state.clone();
        hal_tbl.set(
            "ambient_lux",
            lua.create_function(move |_, ()| Ok(h.lock().unwrap().ambient_lux))?,
        )?;
    }
    {
        let h = hal_state.clone();
        hal_tbl.set(
            "time_ms",
            lua.create_function(move |_, ()| Ok(h.lock().unwrap().epoch_ms))?,
        )?;
    }
    {
        let h = hal_state.clone();
        hal_tbl.set(
            "clock_str",
            lua.create_function(move |_, ()| Ok(h.lock().unwrap().clock_str.clone()))?,
        )?;
    }
    prism.set("hal", hal_tbl)?;

    // prism.storage (persistent KV + unrestricted file access in Trusted Developer Mode)
    let store_tbl = lua.create_table()?;
    {
        let sf = storage_file.clone();
        store_tbl.set(
            "get",
            lua.create_function(move |lua, key: String| {
                let map = load_kv(&sf);
                match map.get(&key) {
                    Some(v) => lua.to_value(v),
                    None => Ok(Value::Nil),
                }
            })?,
        )?;
    }
    {
        let sf = storage_file.clone();
        store_tbl.set(
            "set",
            lua.create_function(move |lua, (key, val): (String, Value)| {
                let mut map = load_kv(&sf);
                let j: serde_json::Value = lua.from_value(val)?;
                map.insert(key, j);
                save_kv(&sf, &map).map_err(mlua::Error::external)?;
                Ok(())
            })?,
        )?;
    }
    {
        let sf = storage_file.clone();
        store_tbl.set(
            "delete",
            lua.create_function(move |_, key: String| {
                let mut map = load_kv(&sf);
                map.remove(&key);
                save_kv(&sf, &map).map_err(mlua::Error::external)?;
                Ok(())
            })?,
        )?;
    }
    {
        let sf = storage_file.clone();
        store_tbl.set(
            "keys",
            lua.create_function(move |lua, ()| {
                let map = load_kv(&sf);
                let keys: Vec<String> = map.keys().cloned().collect();
                lua.to_value(&keys)
            })?,
        )?;
    }
    store_tbl.set(
        "read_file",
        lua.create_function(|_, path: String| fs::read_to_string(&path).map_err(mlua::Error::external))?,
    )?;
    store_tbl.set(
        "write_file",
        lua.create_function(|_, (path, content): (String, String)| {
            if let Some(parent) = Path::new(&path).parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(parent);
                }
            }
            fs::write(&path, content).map_err(mlua::Error::external)
        })?,
    )?;
    prism.set("storage", store_tbl)?;

    // prism.cards (live timeline cards)
    let cards_tbl = lua.create_table()?;
    for method in ["publish", "update"] {
        let eff = effects.clone();
        let aid = app_id.clone();
        let h = hal_state.clone();
        cards_tbl.set(
            method,
            lua.create_function(move |lua, (card_id, spec_val): (String, Value)| {
                let spec: ScreenSpec = lua.from_value(spec_val)?;
                let title = extract_card_title(&spec, &card_id);
                let updated_ms = h.lock().unwrap().epoch_ms;
                eff.push(SdkEffect::PublishCard(LiveCard {
                    card_id: format!("{aid}:{card_id}"),
                    source: format!("lua:{aid}"),
                    title,
                    spec,
                    pinned: false,
                    updated_ms,
                }));
                Ok(())
            })?,
        )?;
    }
    {
        let eff = effects.clone();
        let aid = app_id.clone();
        cards_tbl.set(
            "remove",
            lua.create_function(move |_, card_id: String| {
                eff.push(SdkEffect::RemoveCard {
                    card_id: format!("{aid}:{card_id}"),
                });
                Ok(())
            })?,
        )?;
    }
    prism.set("cards", cards_tbl)?;

    // prism.http (pure-Rust ureq + rustls TLS 1.3 — zero OpenSSL needed on Linux 3.4!)
    let http_tbl = lua.create_table()?;
    http_tbl.set(
        "get",
        lua.create_function(|lua, (url, opts): (String, Option<Table>)| {
            do_http_request(lua, "GET", &url, None, opts)
        })?,
    )?;
    http_tbl.set(
        "post",
        lua.create_function(|lua, (url, body, opts): (String, Option<String>, Option<Table>)| {
            do_http_request(lua, "POST", &url, body, opts)
        })?,
    )?;
    http_tbl.set(
        "request",
        lua.create_function(
            |lua, (method, url, body, opts): (String, String, Option<String>, Option<Table>)| {
                do_http_request(lua, &method, &url, body, opts)
            },
        )?,
    )?;
    prism.set("http", http_tbl)?;

    // prism.ui convenience builders (pure Lua tables matching ScreenSpec JSON schema)
    let ui_tbl = lua.create_table()?;
    lua.load(
        r#"
        return {
            card = function(opts)
                opts = opts or {}
                opts.kind = "card"
                opts.title = opts.title or ""
                opts.body = opts.body or ""
                return opts
            end,
            metric = function(opts)
                opts = opts or {}
                opts.kind = "metric"
                opts.title = opts.title or ""
                opts.value = tostring(opts.value or "")
                return opts
            end,
            list = function(opts)
                opts = opts or {}
                opts.kind = "list"
                opts.title = opts.title or ""
                opts.items = opts.items or {}
                opts.selected = opts.selected or 0
                return opts
            end,
            composite = function(opts)
                opts = opts or {}
                opts.kind = "composite"
                opts.blocks = opts.blocks or {}
                return opts
            end,
            canvas = function(commands, opts)
                local c = opts or {}
                c.kind = "canvas"
                c.commands = commands or {}
                if c.show_status == nil then c.show_status = true end
                return c
            end,
        }
        "#,
    )
    .eval::<Table>()
    .and_then(|t| {
        for pair in t.pairs::<String, Value>() {
            let (k, v) = pair?;
            ui_tbl.set(k, v)?;
        }
        Ok(())
    })?;
    prism.set("ui", ui_tbl)?;

    lua.globals().set("prism", prism)?;
    Ok(lua)
}

fn do_http_request(
    lua: &Lua,
    method: &str,
    url: &str,
    body: Option<String>,
    opts: Option<Table>,
) -> mlua::Result<Table> {
    let mut timeout_ms = 2500u64;
    let mut req_builder = ureq::request(&method.to_ascii_uppercase(), url);
    if let Some(tbl) = opts {
        if let Ok(t) = tbl.get::<u64>("timeout_ms") {
            timeout_ms = t.clamp(100, 15_000);
        }
        if let Ok(headers) = tbl.get::<Table>("headers") {
            for pair in headers.pairs::<String, String>() {
                let (k, v) = pair?;
                req_builder = req_builder.set(&k, &v);
            }
        }
    }
    req_builder = req_builder.timeout(Duration::from_millis(timeout_ms));

    let resp = match body {
        Some(b) => req_builder.send_string(&b),
        None => req_builder.call(),
    };

    let out = lua.create_table()?;
    match resp {
        Ok(r) => {
            let status = r.status();
            let mut text = String::new();
            let _ = r.into_reader().take(256 * 1024).read_to_string(&mut text);
            out.set("ok", true)?;
            out.set("status", status)?;
            out.set("body", text)?;
        }
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            out.set("ok", false)?;
            out.set("status", code)?;
            out.set("body", text)?;
        }
        Err(e) => {
            out.set("ok", false)?;
            out.set("status", 0)?;
            out.set("error", e.to_string())?;
        }
    }
    Ok(out)
}

fn extract_card_title(spec: &ScreenSpec, fallback: &str) -> String {
    match spec {
        ScreenSpec::Card { title, .. }
        | ScreenSpec::Metric { title, .. }
        | ScreenSpec::List { title, .. }
        | ScreenSpec::Split { title, .. } => title.clone(),
        ScreenSpec::Composite { title, .. } => title.clone().unwrap_or_else(|| fallback.into()),
        ScreenSpec::Canvas { .. } => fallback.into(),
    }
}

pub struct LuaRuntime {
    apps_dir: PathBuf,
    storage_dir: PathBuf,
    apps: BTreeMap<String, LuaAppInstance>,
    pub effects: EffectQueue,
    pub hal_state: Arc<Mutex<HalSnapshot>>,
}

impl LuaRuntime {
    pub fn new(apps_dir: PathBuf, storage_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&apps_dir);
        let _ = fs::create_dir_all(&storage_dir);
        Self {
            apps_dir,
            storage_dir,
            apps: BTreeMap::new(),
            effects: EffectQueue::default(),
            hal_state: Arc::new(Mutex::new(HalSnapshot::default())),
        }
    }

    pub fn apps_dir(&self) -> &Path {
        &self.apps_dir
    }

    pub fn update_hal(&self, snap: HalSnapshot) {
        if let Ok(mut guard) = self.hal_state.lock() {
            *guard = snap;
        }
    }

    pub fn scan_and_load_all(&mut self) -> usize {
        let mut count = 0;
        let Ok(entries) = fs::read_dir(&self.apps_dir) else {
            return 0;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.join("manifest.toml").exists())
            .collect();
        dirs.sort();
        for dir in dirs {
            if self.load_app_dir(&dir).is_ok() {
                count += 1;
            }
        }
        count
    }

    pub fn load_app_dir(&mut self, dir: &Path) -> Result<String> {
        let manifest_path = dir.join("manifest.toml");
        let raw = fs::read_to_string(&manifest_path)
            .with_context(|| format!("reading {}", manifest_path.display()))?;
        let manifest: AppManifest = toml::from_str(&raw)
            .with_context(|| format!("parsing {}", manifest_path.display()))?;
        let app_id = manifest.id.clone();

        if let Some(old) = self.apps.remove(&app_id) {
            if let Some(ref lua) = old.lua {
                old.reset_budget();
                if let Ok(func) = lua.globals().get::<Function>("on_unload") {
                    let _ = func.call::<()>(());
                }
            }
        }

        let budget = Arc::new(Mutex::new(CallBudget::new()));
        let mut inst = LuaAppInstance {
            manifest: manifest.clone(),
            dir: dir.to_path_buf(),
            storage_dir: self.storage_dir.clone(),
            lua: None,
            budget: budget.clone(),
            health: AppHealth::Ok,
            last_render: None,
        };

        if !manifest.enabled {
            inst.health = AppHealth::Disabled;
            self.apps.insert(app_id.clone(), inst);
            return Ok(app_id);
        }

        let entry_path = dir.join(&manifest.entry);
        let source = match fs::read_to_string(&entry_path) {
            Ok(s) => s,
            Err(e) => {
                inst.health = AppHealth::Crashed {
                    message: format!("missing entry {}: {e}", manifest.entry),
                    traceback: String::new(),
                };
                self.apps.insert(app_id.clone(), inst);
                return Ok(app_id);
            }
        };

        let lua = build_lua_vm(
            &manifest,
            inst.storage_file(),
            self.effects.clone(),
            self.hal_state.clone(),
            budget,
        )?;
        inst.reset_budget();
        if let Err(err) = lua.load(&source).set_name(&manifest.entry).exec() {
            inst.record_err("load", err);
            self.apps.insert(app_id.clone(), inst);
            return Ok(app_id);
        }
        if let Ok(on_load) = lua.globals().get::<Function>("on_load") {
            inst.reset_budget();
            if let Err(err) = on_load.call::<()>(()) {
                inst.record_err("on_load", err);
            }
        }
        inst.lua = Some(lua);
        self.apps.insert(app_id.clone(), inst);
        Ok(app_id)
    }

    pub fn reload_app(&mut self, app_id: &str) -> Result<AppSummary> {
        let dir = self
            .apps
            .get(app_id)
            .map(|a| a.dir.clone())
            .unwrap_or_else(|| self.apps_dir.join(app_id));
        self.load_app_dir(&dir)?;
        self.app_summary(app_id)
            .with_context(|| format!("app {app_id} not found after reload"))
    }

    pub fn install_app_files(
        &mut self,
        app_id: &str,
        manifest_toml: &str,
        lua_source: &str,
    ) -> Result<AppSummary> {
        let dir = self.apps_dir.join(app_id);
        fs::create_dir_all(&dir)?;
        let parsed: AppManifest = toml::from_str(manifest_toml)
            .with_context(|| "invalid manifest.toml")?;
        fs::write(dir.join("manifest.toml"), manifest_toml)?;
        fs::write(dir.join(&parsed.entry), lua_source)?;
        let loaded_id = self.load_app_dir(&dir)?;
        self.app_summary(&loaded_id)
            .with_context(|| format!("failed to summarize {loaded_id}"))
    }

    pub fn read_app_source(&self, app_id: &str) -> Result<(String, String)> {
        let inst = self
            .apps
            .get(app_id)
            .with_context(|| format!("unknown app: {app_id}"))?;
        let manifest = fs::read_to_string(inst.dir.join("manifest.toml"))?;
        let lua_src = fs::read_to_string(inst.dir.join(&inst.manifest.entry))?;
        Ok((manifest, lua_src))
    }

    pub fn set_app_enabled(&mut self, app_id: &str, enabled: bool) -> Result<AppSummary> {
        let dir = self
            .apps
            .get(app_id)
            .map(|a| a.dir.clone())
            .with_context(|| format!("unknown app: {app_id}"))?;
        let manifest_path = dir.join("manifest.toml");
        let raw = fs::read_to_string(&manifest_path)?;
        let mut manifest: AppManifest = toml::from_str(&raw)?;
        manifest.enabled = enabled;
        fs::write(&manifest_path, toml::to_string_pretty(&manifest)?)?;
        self.load_app_dir(&dir)?;
        self.app_summary(app_id)
            .with_context(|| format!("missing app {app_id}"))
    }

    pub fn list_apps(&self) -> Vec<AppSummary> {
        self.apps.values().map(summarize).collect()
    }

    pub fn app_summary(&self, app_id: &str) -> Option<AppSummary> {
        self.apps.get(app_id).map(summarize)
    }

    pub fn tick_all(&mut self, dt_ms: u64) {
        let ids: Vec<String> = self.apps.keys().cloned().collect();
        for id in ids {
            let Some(inst) = self.apps.get_mut(&id) else {
                continue;
            };
            if !matches!(inst.health, AppHealth::Ok) {
                continue;
            }
            let Some(lua) = inst.lua.as_ref() else {
                continue;
            };
            if let Ok(func) = lua.globals().get::<Function>("on_tick") {
                inst.reset_budget();
                if let Err(err) = func.call::<()>(dt_ms) {
                    inst.record_err("on_tick", err);
                }
            }
        }
    }

    pub fn render_app(&mut self, app_id: &str) -> Result<ScreenSpec, AppHealth> {
        let Some(inst) = self.apps.get_mut(app_id) else {
            return Err(AppHealth::Crashed {
                message: format!("App '{app_id}' is not installed"),
                traceback: String::new(),
            });
        };
        if !matches!(inst.health, AppHealth::Ok) {
            return Err(inst.health.clone());
        }
        let Some(lua) = inst.lua.as_ref() else {
            return Err(AppHealth::Crashed {
                message: "Lua VM not initialized".into(),
                traceback: String::new(),
            });
        };
        let func: Function = match lua.globals().get("on_render") {
            Ok(f) => f,
            Err(_) => {
                return Ok(ScreenSpec::Card {
                    title: inst.manifest.name.clone(),
                    body: "App running (define on_render() to draw UI).".into(),
                    subtitle: Some(inst.manifest.version.clone()),
                    footer: Some("Swipe down to return Home".into()),
                    accent: Some("cyan".into()),
                    icon: Some(inst.manifest.icon.clone()),
                    progress: None,
                });
            }
        };
        inst.reset_budget();
        match func.call::<Value>(()) {
            Ok(val) => match lua.from_value::<ScreenSpec>(val) {
                Ok(spec) => {
                    inst.last_render = Some(spec.clone());
                    Ok(spec)
                }
                Err(e) => {
                    inst.record_err("on_render(decode)", e);
                    Err(inst.health.clone())
                }
            },
            Err(err) => {
                inst.record_err("on_render", err);
                Err(inst.health.clone())
            }
        }
    }

    pub fn dispatch_gesture(&mut self, app_id: &str, gesture_name: &str) -> bool {
        let Some(inst) = self.apps.get_mut(app_id) else {
            return false;
        };
        if !matches!(inst.health, AppHealth::Ok) {
            return false;
        }
        let Some(lua) = inst.lua.as_ref() else {
            return false;
        };
        if let Ok(func) = lua.globals().get::<Function>("on_gesture") {
            inst.reset_budget();
            match func.call::<Option<bool>>(gesture_name) {
                Ok(handled) => handled.unwrap_or(false),
                Err(err) => {
                    inst.record_err("on_gesture", err);
                    false
                }
            }
        } else {
            false
        }
    }

    pub fn dispatch_message(&mut self, app_id: &str, payload: &serde_json::Value) -> bool {
        let Some(inst) = self.apps.get_mut(app_id) else {
            return false;
        };
        if !matches!(inst.health, AppHealth::Ok) {
            return false;
        }
        let Some(lua) = inst.lua.as_ref() else {
            return false;
        };
        if let Ok(func) = lua.globals().get::<Function>("on_message") {
            inst.reset_budget();
            if let Ok(v) = lua.to_value(payload) {
                if let Err(err) = func.call::<()>(v) {
                    inst.record_err("on_message", err);
                    return false;
                }
                return true;
            }
        }
        false
    }

    pub fn dispatch_camera_button(&mut self, app_id: Option<&str>) -> bool {
        let targets: Vec<String> = match app_id {
            Some(id) => vec![id.to_string()],
            None => self
                .apps
                .values()
                .filter(|a| a.manifest.camera_hook && matches!(a.health, AppHealth::Ok))
                .map(|a| a.manifest.id.clone())
                .collect(),
        };
        let mut handled = false;
        for id in targets {
            let Some(inst) = self.apps.get_mut(&id) else {
                continue;
            };
            if let Some(lua) = inst.lua.as_ref() {
                if let Ok(func) = lua.globals().get::<Function>("on_camera_button") {
                    inst.reset_budget();
                    match func.call::<()>(()) {
                        Ok(()) => handled = true,
                        Err(err) => inst.record_err("on_camera_button", err),
                    }
                }
            }
        }
        handled
    }
}

fn summarize(inst: &LuaAppInstance) -> AppSummary {
    AppSummary {
        id: inst.manifest.id.clone(),
        name: inst.manifest.name.clone(),
        version: inst.manifest.version.clone(),
        description: inst.manifest.description.clone(),
        icon: inst.manifest.icon.clone(),
        enabled: inst.manifest.enabled,
        camera_hook: inst.manifest.camera_hook,
        health: inst.health.clone(),
        source_path: inst.dir.join(&inst.manifest.entry).display().to_string(),
    }
}
