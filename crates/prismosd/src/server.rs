use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path as AxPath, State};
use axum::http::{header, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use prism_core::{is_trusted_source, EngineStatus, PrismEngine};
use prism_gfx::ScreenSpec;
use prism_hal::{now_epoch_ms, AudioEvent, Gesture, ImuSample, SimHal, WifiProfile};
use prism_sdk::LiveCard;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tower_http::cors::CorsLayer;

static SIM_HTML: &str = include_str!("../../../web/simulator/index.html");
static SIM_CSS: &str = include_str!("../../../web/simulator/sim.css");
static SIM_JS: &str = include_str!("../../../web/simulator/sim.js");

static COMP_HTML: &str = include_str!("../../../web/companion/index.html");
static COMP_CSS: &str = include_str!("../../../web/companion/companion.css");
static COMP_JS: &str = include_str!("../../../web/companion/companion.js");

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<Mutex<PrismEngine>>,
    pub sim_hal: Option<SimHal>,
    pub frame_tx: broadcast::Sender<Vec<u8>>,
    pub status_tx: broadcast::Sender<EngineStatus>,
    pub audio_tx: broadcast::Sender<AudioEvent>,
    pub sim_mode: bool,
}

pub fn build_router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/api/v1/status", get(get_status))
        .route("/api/v1/frame.png", get(get_frame_png))
        .route("/api/v1/gesture", post(post_gesture))
        .route("/api/v1/apps", get(get_apps))
        .route("/api/v1/apps/install", post(post_install_app))
        .route("/api/v1/apps/:id/source", get(get_app_source))
        .route("/api/v1/apps/:id/launch", post(post_launch_app))
        .route("/api/v1/apps/:id/reload", post(post_reload_app))
        .route("/api/v1/apps/:id/message", post(post_app_message))
        .route("/api/v1/cards", get(get_cards).post(post_card).delete(delete_all_cards))
        .route("/api/v1/cards/:id", delete(delete_card))
        .route("/api/v1/notify", post(post_notify))
        .route("/api/v1/wifi/profiles", get(get_wifi_profiles).post(post_wifi_profile))
        .route("/api/v1/wifi/profiles/:ssid", delete(delete_wifi_profile))
        .route("/api/v1/settings", post(post_settings))
        .route("/api/v1/logs", get(get_logs))
        .route("/api/v1/sim/env", post(post_sim_env))
        .route("/api/v1/ws", get(ws_handler))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth_middleware));

    Router::new()
        .route("/", get(|| async { Html(SIM_HTML) }))
        .route("/sim.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], SIM_CSS) }))
        .route("/sim.js", get(|| async { ([(header::CONTENT_TYPE, "application/javascript; charset=utf-8")], SIM_JS) }))
        .route("/companion", get(|| async { Html(COMP_HTML) }))
        .route("/companion.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], COMP_CSS) }))
        .route("/companion.js", get(|| async { ([(header::CONTENT_TYPE, "application/javascript; charset=utf-8")], COMP_JS) }))
        .route("/favicon.ico", get(|| async { StatusCode::NO_CONTENT }))
        .route("/api/v1/auth/pair/start", post(post_pair_start))
        .route("/api/v1/auth/pair/verify", post(post_pair_verify))
        .merge(protected)
        .layer(CorsLayer::permissive())
        .with_state(state)
}

async fn auth_middleware(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let trusted = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| is_trusted_source(ci.0.ip(), state.sim_mode))
        .unwrap_or(state.sim_mode);

    if trusted {
        return next.run(req).await;
    }

    let bearer = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "));

    let query_tok = req.uri().query().and_then(|q| {
        q.split('&')
            .find_map(|kv| kv.strip_prefix("token="))
    });

    let candidate = bearer.or(query_tok);
    if let Some(tok) = candidate {
        let valid = state.engine.lock().unwrap().tokens.validate_bearer(tok);
        if valid {
            return next.run(req).await;
        }
    }

    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "pairing required", "pair_endpoint": "/api/v1/auth/pair/start" })),
    )
        .into_response()
}

async fn get_status(State(state): State<AppState>) -> Json<EngineStatus> {
    Json(state.engine.lock().unwrap().status())
}

async fn get_frame_png(State(state): State<AppState>) -> Response {
    let png = state.engine.lock().unwrap().hal.snapshot_png();
    match png {
        Ok(bytes) => ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "no-store")], bytes).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct GestureReq {
    gesture: String,
}

async fn post_gesture(State(state): State<AppState>, Json(req): Json<GestureReq>) -> Response {
    let Some(g) = Gesture::parse_name(&req.gesture) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "unknown gesture" }))).into_response();
    };
    let mut eng = state.engine.lock().unwrap();
    eng.handle_gesture(g);
    eng.render_frame();
    let st = eng.status();
    let png = eng.hal.snapshot_png().ok();
    drop(eng);
    let _ = state.status_tx.send(st.clone());
    if let Some(p) = png {
        let _ = state.frame_tx.send(p);
    }
    Json(json!({ "ok": true, "view": st.view })).into_response()
}

async fn get_apps(State(state): State<AppState>) -> Response {
    Json(state.engine.lock().unwrap().list_apps()).into_response()
}

async fn get_app_source(State(state): State<AppState>, AxPath(id): AxPath<String>) -> Response {
    let eng = state.engine.lock().unwrap();
    match eng.lua.read_app_source(&id) {
        Ok((manifest, lua)) => Json(json!({ "id": id, "manifest": manifest, "lua": lua })).into_response(),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

#[derive(Deserialize)]
struct InstallAppReq {
    id: String,
    manifest: String,
    lua: String,
    #[serde(default)]
    launch: bool,
}

async fn post_install_app(State(state): State<AppState>, Json(req): Json<InstallAppReq>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    match eng.lua.install_app_files(&req.id, &req.manifest, &req.lua) {
        Ok(summary) => {
            eng.logs.push("info", "sdk", format!("installed/reloaded app '{}'", summary.id));
            if req.launch {
                eng.launch_app(&summary.id);
            }
            eng.render_frame();
            Json(summary).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn post_launch_app(State(state): State<AppState>, AxPath(id): AxPath<String>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    eng.launch_app(&id);
    eng.render_frame();
    Json(json!({ "ok": true, "app": id })).into_response()
}

async fn post_reload_app(State(state): State<AppState>, AxPath(id): AxPath<String>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    match eng.lua.reload_app(&id) {
        Ok(summary) => {
            eng.render_frame();
            Json(summary).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn post_app_message(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
    Json(payload): Json<Value>,
) -> Response {
    let mut eng = state.engine.lock().unwrap();
    let handled = eng.lua.dispatch_message(&id, &payload);
    eng.drain_sdk_effects();
    eng.render_frame();
    Json(json!({ "ok": true, "handled": handled })).into_response()
}

async fn get_cards(State(state): State<AppState>) -> Response {
    Json(state.engine.lock().unwrap().cards.clone()).into_response()
}

#[derive(Deserialize)]
struct PushCardReq {
    card_id: String,
    title: String,
    spec: ScreenSpec,
    #[serde(default)]
    pinned: bool,
}

async fn post_card(State(state): State<AppState>, Json(req): Json<PushCardReq>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    let card = LiveCard {
        card_id: req.card_id,
        source: "http".into(),
        title: req.title,
        spec: req.spec,
        pinned: req.pinned,
        updated_ms: now_epoch_ms(),
    };
    eng.upsert_card(card.clone());
    eng.render_frame();
    Json(json!({ "ok": true, "card_id": card.card_id })).into_response()
}

async fn delete_card(State(state): State<AppState>, AxPath(id): AxPath<String>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    let removed = eng.remove_card(&id);
    eng.render_frame();
    Json(json!({ "ok": true, "removed": removed })).into_response()
}

async fn delete_all_cards(State(state): State<AppState>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    eng.cards.clear();
    eng.render_frame();
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct NotifyReq {
    title: String,
    body: String,
    #[serde(default = "default_src")]
    source: String,
}
fn default_src() -> String {
    "http".into()
}

async fn post_notify(State(state): State<AppState>, Json(req): Json<NotifyReq>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    let item = eng.push_notification(req.title, req.body, req.source);
    eng.render_frame();
    Json(item).into_response()
}

async fn get_wifi_profiles(State(state): State<AppState>) -> Response {
    Json(state.engine.lock().unwrap().hal.profiles()).into_response()
}

async fn post_wifi_profile(State(state): State<AppState>, Json(profile): Json<WifiProfile>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    match eng.add_wifi_profile(profile) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn delete_wifi_profile(State(state): State<AppState>, AxPath(ssid): AxPath<String>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    let _ = eng.hal.remove_profile(&ssid);
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct SettingsPatch {
    brightness: Option<u8>,
    sleep_timeout_secs: Option<u64>,
    camera_binding: Option<String>,
    byo_endpoint: Option<String>,
    muted: Option<bool>,
}

async fn post_settings(State(state): State<AppState>, Json(patch): Json<SettingsPatch>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    if let Some(b) = patch.brightness {
        let clamped = b.min(100);
        eng.settings.brightness = clamped;
        let _ = eng.hal.set_brightness(clamped);
    }
    if let Some(s) = patch.sleep_timeout_secs {
        eng.settings.sleep_timeout_secs = s;
    }
    if let Some(c) = patch.camera_binding {
        eng.settings.camera_binding = c;
    }
    if let Some(u) = patch.byo_endpoint {
        eng.settings.byo_endpoint = u;
    }
    if let Some(m) = patch.muted {
        eng.settings.muted = m;
        eng.hal.set_muted(m);
    }
    eng.save_settings();
    eng.render_frame();
    Json(eng.settings.clone()).into_response()
}

async fn get_logs(State(state): State<AppState>) -> Response {
    Json(state.engine.lock().unwrap().logs.recent(150)).into_response()
}

#[derive(Deserialize)]
struct SimEnvReq {
    battery_pct: Option<u8>,
    charging: Option<bool>,
    temp_c: Option<f32>,
    wifi_enabled: Option<bool>,
    imu: Option<ImuSample>,
    ambient_lux: Option<f32>,
    wink: Option<bool>,
}

async fn post_sim_env(State(state): State<AppState>, Json(req): Json<SimEnvReq>) -> Response {
    let Some(ref sim) = state.sim_hal else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not in sim mode" }))).into_response();
    };
    sim.update_env(
        req.battery_pct,
        req.charging,
        req.temp_c,
        req.wifi_enabled,
        req.imu,
        req.ambient_lux,
        req.wink,
    );
    let mut eng = state.engine.lock().unwrap();
    eng.step();
    Json(eng.status()).into_response()
}

#[derive(Deserialize)]
struct PairStartReq {
    #[serde(default = "default_label")]
    label: String,
}
fn default_label() -> String {
    "Wi-Fi Client".into()
}

async fn post_pair_start(State(state): State<AppState>, Json(req): Json<PairStartReq>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    let ch = eng.tokens.start_pairing(req.label);
    eng.wake();
    eng.render_frame();
    // Never leak the PIN over untrusted Wi-Fi response: display on Glass prism only.
    Json(json!({ "ok": true, "expires_ms": ch.expires_ms, "message": "Enter the 6-digit PIN shown on the Glass prism" })).into_response()
}

#[derive(Deserialize)]
struct PairVerifyReq {
    pin: String,
    label: Option<String>,
}

async fn post_pair_verify(State(state): State<AppState>, Json(req): Json<PairVerifyReq>) -> Response {
    let mut eng = state.engine.lock().unwrap();
    if let Some((token, entry)) = eng.tokens.verify_pin_and_issue(&req.pin, req.label) {
        eng.show_toast(format!("Paired: {}", entry.label), 3);
        eng.render_frame();
        Json(json!({ "ok": true, "token": token, "id": entry.id, "label": entry.label })).into_response()
    } else {
        (StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid or expired PIN" }))).into_response()
    }
}

async fn ws_handler(State(state): State<AppState>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();
    let mut frame_rx = state.frame_tx.subscribe();
    let mut status_rx = state.status_tx.subscribe();
    let mut audio_rx = state.audio_tx.subscribe();
    let mut log_rx = state.engine.lock().unwrap().logs.tx.subscribe();

    // Send initial snapshot immediately (drop MutexGuard before awaiting).
    let init_png = state.engine.lock().unwrap().hal.snapshot_png().ok();
    if let Some(png) = init_png {
        let _ = sender.send(Message::Binary(png)).await;
    }
    let init_status = state.engine.lock().unwrap().status();
    let _ = sender
        .send(Message::Text(json!({ "type": "status", "data": init_status }).to_string()))
        .await;

    loop {
        tokio::select! {
            incoming = receiver.next() => {
                if incoming.is_none() {
                    break;
                }
            }
            Ok(png) = frame_rx.recv() => {
                if sender.send(Message::Binary(png)).await.is_err() {
                    break;
                }
            }
            Ok(st) = status_rx.recv() => {
                if sender.send(Message::Text(json!({ "type": "status", "data": st }).to_string())).await.is_err() {
                    break;
                }
            }
            Ok(aud) = audio_rx.recv() => {
                if sender.send(Message::Text(json!({ "type": "audio", "data": aud }).to_string())).await.is_err() {
                    break;
                }
            }
            Ok(log) = log_rx.recv() => {
                if sender.send(Message::Text(json!({ "type": "log", "data": log }).to_string())).await.is_err() {
                    break;
                }
            }
        }
    }
}
