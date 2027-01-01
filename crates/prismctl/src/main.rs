use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Default, Serialize, Deserialize)]
struct CliConfig {
    host: Option<String>,
    token: Option<String>,
}

#[derive(Parser)]
#[command(name = "prismctl", version, about = "PrismOS developer and provisioning CLI for Google Glass XE")]
struct Cli {
    /// Target PrismOS URL (e.g. http://172.16.42.1:8080 or http://localhost:8080)
    #[arg(long, env = "PRISMOS_HOST")]
    host: Option<String>,

    /// Bearer token for paired Wi-Fi connections
    #[arg(long, env = "PRISMOS_TOKEN")]
    token: Option<String>,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Scaffold a new editable Lua SDK app directory
    Init {
        id: String,
        #[arg(long)]
        name: Option<String>,
    },
    /// Run the PrismOS simulator via prismosd
    Sim {
        #[arg(long)]
        headless: bool,
        #[arg(long)]
        script: Option<PathBuf>,
        #[arg(long, default_value = "apps")]
        apps_dir: PathBuf,
        #[arg(long, default_value = "0.0.0.0:8080")]
        listen: String,
    },
    /// Pair over Wi-Fi using the 6-digit PIN displayed on Glass
    Pair {
        #[arg(long, default_value = "prismctl")]
        label: String,
        #[arg(long)]
        pin: Option<String>,
    },
    /// Push and hot-reload a Lua app directory onto Glass or the simulator
    Push {
        path: PathBuf,
        #[arg(long)]
        launch: bool,
        #[arg(long)]
        watch: bool,
    },
    /// Manage live timeline cards
    Card {
        #[command(subcommand)]
        action: CardCmd,
    },
    /// Manage Wi-Fi profiles on Glass
    Wifi {
        #[command(subcommand)]
        action: WifiCmd,
    },
    /// Stream or print recent runtime and SDK logs
    Logs {
        #[arg(short, long)]
        follow: bool,
    },
    /// Show device status and telemetry
    Status,
    /// Save a 640x360 PNG screenshot of the Glass display
    Screenshot {
        #[arg(default_value = "prismos-shot.png")]
        out: PathBuf,
    },
    /// Inject a gesture event (tap, swipe_forward, swipe_backward, swipe_down, two_finger_tap, camera_press, power_press)
    Gesture {
        name: String,
    },
}

#[derive(Subcommand)]
enum CardCmd {
    Send {
        id: String,
        title: String,
        body: String,
        #[arg(long, default_value = "cyan")]
        accent: String,
    },
    List,
    Clear,
}

#[derive(Subcommand)]
enum WifiCmd {
    Add {
        ssid: String,
        #[arg(default_value = "")]
        psk: String,
        #[arg(long, default_value_t = 50)]
        priority: i32,
    },
    List,
    Remove {
        ssid: String,
    },
}

fn config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config/prismctl/config.toml")
}

fn load_config() -> CliConfig {
    fs::read_to_string(config_path())
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_config(cfg: &CliConfig) -> Result<()> {
    let p = config_path();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(p, toml::to_string_pretty(cfg)?)?;
    Ok(())
}

fn api_call(host: &str, token: Option<&str>, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
    let url = format!("{}{}", host.trim_end_matches('/'), path);
    let mut req = ureq::request(method, &url).set("Content-Type", "application/json");
    if let Some(t) = token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    let resp = match body {
        Some(v) => req.send_string(&v.to_string()),
        None => req.call(),
    }
    .with_context(|| format!("{method} {url} failed"))?;
    let val: Value = resp.into_json()?;
    Ok(val)
}

fn push_app(host: &str, token: Option<&str>, dir: &Path, launch: bool) -> Result<()> {
    let manifest_raw = fs::read_to_string(dir.join("manifest.toml"))
        .with_context(|| format!("missing manifest.toml in {}", dir.display()))?;
    let parsed: toml::Value = toml::from_str(&manifest_raw)?;
    let id = parsed
        .get("id")
        .and_then(|v| v.as_str())
        .context("manifest.toml missing 'id'")?;
    let entry = parsed
        .get("entry")
        .and_then(|v| v.as_str())
        .unwrap_or("main.lua");
    let lua_src = fs::read_to_string(dir.join(entry))
        .with_context(|| format!("missing {entry} in {}", dir.display()))?;
    let res = api_call(
        host,
        token,
        "POST",
        "/api/v1/apps/install",
        Some(json!({ "id": id, "manifest": manifest_raw, "lua": lua_src, "launch": launch })),
    )?;
    println!("{}", serde_json::to_string_pretty(&res)?);
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cfg = load_config();
    let host = cli
        .host
        .or(cfg.host.clone())
        .unwrap_or_else(|| "http://127.0.0.1:8080".into());
    let token = cli.token.or(cfg.token.clone());

    match cli.cmd {
        Cmd::Init { id, name } => {
            let display = name.unwrap_or_else(|| id.clone());
            let dir = PathBuf::from(&id);
            fs::create_dir_all(&dir)?;
            fs::write(
                dir.join("manifest.toml"),
                format!("id = \"{id}\"\nname = \"{display}\"\nversion = \"0.1.0\"\nentry = \"main.lua\"\nicon = \"code\"\nenabled = true\n"),
            )?;
            fs::write(
                dir.join("main.lua"),
                format!(
                    "function on_render()\n  return prism.ui.card({{\n    title = \"{display}\",\n    subtitle = \"PRISMOS LUA APP\",\n    body = \"Push with: prismctl push {id} --launch\",\n    footer = \"Swipe down: Home\",\n    accent = \"cyan\",\n    icon = \"code\",\n  }})\nend\n"
                ),
            )?;
            println!("Created Lua SDK app in ./{id}/");
        }
        Cmd::Sim {
            headless,
            script,
            apps_dir,
            listen,
        } => {
            let mut cmd = Command::new("prismosd");
            if headless {
                cmd.args(["--mode", "headless", "--apps-dir"])
                    .arg(&apps_dir);
                if let Some(s) = script {
                    cmd.arg("--script").arg(s);
                }
            } else {
                cmd.args(["--mode", "sim", "--listen", &listen, "--apps-dir"])
                    .arg(&apps_dir);
            }
            let status = cmd.status().context("failed to launch prismosd (ensure it is in PATH)")?;
            std::process::exit(status.code().unwrap_or(1));
        }
        Cmd::Pair { label, pin } => {
            if let Some(code) = pin {
                let res = api_call(
                    &host,
                    None,
                    "POST",
                    "/api/v1/auth/pair/verify",
                    Some(json!({ "pin": code, "label": label })),
                )?;
                let tok = res["token"]
                    .as_str()
                    .context("response missing token")?
                    .to_string();
                let mut new_cfg = load_config();
                new_cfg.host = Some(host.clone());
                new_cfg.token = Some(tok);
                save_config(&new_cfg)?;
                println!("Paired with {host} and saved token to {}", config_path().display());
            } else {
                let res = api_call(
                    &host,
                    None,
                    "POST",
                    "/api/v1/auth/pair/start",
                    Some(json!({ "label": label })),
                )?;
                println!("{}", res["message"].as_str().unwrap_or("Check Glass display for 6-digit PIN"));
                println!("Then run: prismctl --host {host} pair --pin <6_DIGITS> --label {label}");
            }
        }
        Cmd::Push { path, launch, watch } => {
            push_app(&host, token.as_deref(), &path, launch)?;
            if watch {
                println!("Watching {} for changes (Ctrl-C to stop)...", path.display());
                let mut last_sig = dir_signature(&path);
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    let sig = dir_signature(&path);
                    if sig != last_sig {
                        last_sig = sig;
                        if let Err(e) = push_app(&host, token.as_deref(), &path, launch) {
                            eprintln!("push failed: {e}");
                        }
                    }
                }
            }
        }
        Cmd::Card { action } => match action {
            CardCmd::Send {
                id,
                title,
                body,
                accent,
            } => {
                let res = api_call(
                    &host,
                    token.as_deref(),
                    "POST",
                    "/api/v1/cards",
                    Some(json!({
                        "card_id": id,
                        "title": title,
                        "spec": {
                            "kind": "card",
                            "title": title,
                            "body": body,
                            "subtitle": "PRISMCTL CARD",
                            "accent": accent,
                            "icon": "code"
                        }
                    })),
                )?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
            CardCmd::List => {
                let res = api_call(&host, token.as_deref(), "GET", "/api/v1/cards", None)?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
            CardCmd::Clear => {
                let res = api_call(&host, token.as_deref(), "DELETE", "/api/v1/cards", None)?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
        },
        Cmd::Wifi { action } => match action {
            WifiCmd::Add {
                ssid,
                psk,
                priority,
            } => {
                let res = api_call(
                    &host,
                    token.as_deref(),
                    "POST",
                    "/api/v1/wifi/profiles",
                    Some(json!({ "ssid": ssid, "psk": psk, "priority": priority })),
                )?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
            WifiCmd::List => {
                let res = api_call(&host, token.as_deref(), "GET", "/api/v1/wifi/profiles", None)?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
            WifiCmd::Remove { ssid } => {
                let res = api_call(
                    &host,
                    token.as_deref(),
                    "DELETE",
                    &format!("/api/v1/wifi/profiles/{ssid}"),
                    None,
                )?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
        },
        Cmd::Logs { follow } => {
            let mut last_seq = 0u64;
            loop {
                let val = api_call(&host, token.as_deref(), "GET", "/api/v1/logs", None)?;
                if let Some(arr) = val.as_array() {
                    for e in arr {
                        let seq = e["seq"].as_u64().unwrap_or(0);
                        if seq > last_seq {
                            last_seq = seq;
                            println!(
                                "[{}] ({}) {}",
                                e["level"].as_str().unwrap_or("info").to_ascii_uppercase(),
                                e["source"].as_str().unwrap_or(""),
                                e["message"].as_str().unwrap_or("")
                            );
                        }
                    }
                }
                if !follow {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(800));
            }
        }
        Cmd::Status => {
            let res = api_call(&host, token.as_deref(), "GET", "/api/v1/status", None)?;
            println!("{}", serde_json::to_string_pretty(&res)?);
        }
        Cmd::Screenshot { out } => {
            let url = format!("{}/api/v1/frame.png", host.trim_end_matches('/'));
            let mut req = ureq::get(&url);
            if let Some(t) = token.as_deref() {
                req = req.set("Authorization", &format!("Bearer {t}"));
            }
            let resp = req.call()?;
            let mut bytes = Vec::new();
            resp.into_reader().read_to_end(&mut bytes)?;
            fs::write(&out, &bytes)?;
            println!("Saved screenshot to {} ({} bytes)", out.display(), bytes.len());
        }
        Cmd::Gesture { name } => {
            let res = api_call(
                &host,
                token.as_deref(),
                "POST",
                "/api/v1/gesture",
                Some(json!({ "gesture": name })),
            )?;
            println!("{}", serde_json::to_string_pretty(&res)?);
        }
    }
    Ok(())
}

fn dir_signature(dir: &Path) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            if let Ok(meta) = e.metadata() {
                if meta.is_file() {
                    let secs = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    out.push((e.file_name().to_string_lossy().into_owned(), secs ^ meta.len()));
                }
            }
        }
    }
    out.sort();
    out
}
