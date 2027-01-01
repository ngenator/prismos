use crate::manifest::{EffectQueue, HalSnapshot, LiveCard, SdkEffect};
use prism_gfx::ScreenSpec;
use prism_hal::ChimeKind;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::broadcast;
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcEvent {
    pub event: String,
    pub data: Value,
}

#[derive(Debug, Deserialize)]
struct RpcRequest {
    #[serde(default)]
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

pub struct IpcServerHandle {
    pub socket_path: PathBuf,
    pub event_tx: broadcast::Sender<IpcEvent>,
}

impl IpcServerHandle {
    pub fn emit(&self, event: &str, data: Value) {
        let _ = self.event_tx.send(IpcEvent {
            event: event.to_string(),
            data,
        });
    }
}

pub fn spawn_ipc_server(
    socket_path: PathBuf,
    effects: EffectQueue,
    hal_state: Arc<Mutex<HalSnapshot>>,
) -> anyhow::Result<IpcServerHandle> {
    if let Some(parent) = socket_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if socket_path.exists() {
        let _ = std::fs::remove_file(&socket_path);
    }
    let listener = UnixListener::bind(&socket_path)?;
    let (event_tx, _) = broadcast::channel(64);
    let tx_clone = event_tx.clone();
    let path_log = socket_path.clone();

    tokio::spawn(async move {
        info!(socket = %path_log.display(), "IPC JSON-RPC server listening");
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let eff = effects.clone();
                    let hal = hal_state.clone();
                    let rx = tx_clone.subscribe();
                    tokio::spawn(async move {
                        if let Err(e) = handle_client(stream, eff, hal, rx).await {
                            warn!(error = %e, "IPC client closed with error");
                        }
                    });
                }
                Err(e) => {
                    warn!(error = %e, "IPC accept error");
                    break;
                }
            }
        }
    });

    Ok(IpcServerHandle {
        socket_path,
        event_tx,
    })
}

async fn handle_client(
    stream: UnixStream,
    effects: EffectQueue,
    hal_state: Arc<Mutex<HalSnapshot>>,
    mut event_rx: broadcast::Receiver<IpcEvent>,
) -> anyhow::Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    let mut client_name = "ipc".to_string();
    let mut subscribed = false;

    loop {
        tokio::select! {
            maybe_line = lines.next_line() => {
                let Some(line) = maybe_line? else {
                    break;
                };
                if line.trim().is_empty() {
                    continue;
                }
                let req: RpcRequest = match serde_json::from_str(&line) {
                    Ok(r) => r,
                    Err(e) => {
                        let resp = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}});
                        writer.write_all(format!("{resp}\n").as_bytes()).await?;
                        continue;
                    }
                };

                let result = dispatch_rpc(&req.method, &req.params, &mut client_name, &mut subscribed, &effects, &hal_state);
                let resp = match result {
                    Ok(val) => json!({"jsonrpc": "2.0", "id": req.id, "result": val}),
                    Err(msg) => json!({"jsonrpc": "2.0", "id": req.id, "error": {"code": -32000, "message": msg}}),
                };
                writer.write_all(format!("{resp}\n").as_bytes()).await?;
                writer.flush().await?;
            }
            ev = event_rx.recv(), if subscribed => {
                if let Ok(event) = ev {
                    let msg = json!({
                        "jsonrpc": "2.0",
                        "method": format!("event.{}", event.event),
                        "params": event.data,
                    });
                    writer.write_all(format!("{msg}\n").as_bytes()).await?;
                    writer.flush().await?;
                }
            }
        }
    }
    Ok(())
}

fn dispatch_rpc(
    method: &str,
    params: &Value,
    client_name: &mut String,
    subscribed: &mut bool,
    effects: &EffectQueue,
    hal_state: &Arc<Mutex<HalSnapshot>>,
) -> Result<Value, String> {
    match method {
        "sdk.register" => {
            if let Some(name) = params.get("name").and_then(|v| v.as_str()) {
                *client_name = name.to_string();
            }
            effects.push(SdkEffect::Log {
                level: "info".into(),
                source: format!("ipc:{client_name}"),
                message: "native IPC client registered".into(),
            });
            Ok(json!({ "ok": true, "client": client_name, "protocol": "prismos-jsonrpc-2.0" }))
        }
        "events.subscribe" => {
            *subscribed = true;
            Ok(json!({ "subscribed": true }))
        }
        "card.publish" => {
            let card_id = params
                .get("card_id")
                .and_then(|v| v.as_str())
                .unwrap_or("default");
            let spec_val = params
                .get("spec")
                .ok_or_else(|| "missing params.spec".to_string())?;
            let spec: ScreenSpec =
                serde_json::from_value(spec_val.clone()).map_err(|e| e.to_string())?;
            let title = params
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or(card_id)
                .to_string();
            let pinned = params.get("pinned").and_then(|v| v.as_bool()).unwrap_or(false);
            let updated_ms = hal_state.lock().unwrap().epoch_ms;
            let full_id = format!("{client_name}:{card_id}");
            effects.push(SdkEffect::PublishCard(LiveCard {
                card_id: full_id.clone(),
                source: format!("ipc:{client_name}"),
                title,
                spec,
                pinned,
                updated_ms,
            }));
            Ok(json!({ "ok": true, "card_id": full_id }))
        }
        "card.remove" => {
            let card_id = params
                .get("card_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "missing params.card_id".to_string())?;
            effects.push(SdkEffect::RemoveCard {
                card_id: format!("{client_name}:{card_id}"),
            });
            Ok(json!({ "ok": true }))
        }
        "ui.render" => {
            let spec_val = params
                .get("spec")
                .ok_or_else(|| "missing params.spec".to_string())?;
            let spec: ScreenSpec =
                serde_json::from_value(spec_val.clone()).map_err(|e| e.to_string())?;
            effects.push(SdkEffect::RenderOverride {
                source: format!("ipc:{client_name}"),
                spec,
            });
            Ok(json!({ "ok": true }))
        }
        "notify.push" => {
            let title = params
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Notification")
                .to_string();
            let body = params
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            effects.push(SdkEffect::Notify { title, body });
            Ok(json!({ "ok": true }))
        }
        "audio.chime" => {
            let kind = params
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("notify");
            effects.push(SdkEffect::Chime(ChimeKind::parse_name(kind)));
            Ok(json!({ "ok": true }))
        }
        "audio.tone" => {
            let freq_hz = params.get("freq_hz").and_then(|v| v.as_u64()).unwrap_or(880) as u32;
            let duration_ms = params
                .get("duration_ms")
                .and_then(|v| v.as_u64())
                .unwrap_or(100) as u32;
            effects.push(SdkEffect::Tone {
                freq_hz,
                duration_ms,
            });
            Ok(json!({ "ok": true }))
        }
        "hal.telemetry" => {
            let snap = hal_state.lock().unwrap().clone();
            Ok(json!({
                "telemetry": snap.telemetry,
                "wifi": snap.wifi,
                "imu": snap.imu,
                "ambient_lux": snap.ambient_lux,
            }))
        }
        other => Err(format!("unknown method: {other}")),
    }
}

pub fn default_ipc_socket_path(data_dir: &Path) -> PathBuf {
    let run_dir = Path::new("/run/prismos");
    if run_dir.exists() && run_dir.metadata().map(|m| !m.permissions().readonly()).unwrap_or(false) {
        run_dir.join("ipc.sock")
    } else {
        data_dir.join("ipc.sock")
    }
}
