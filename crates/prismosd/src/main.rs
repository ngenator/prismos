mod headless;
mod mdns;
mod server;

use anyhow::Result;
use clap::{Parser, ValueEnum};
use prism_core::PrismEngine;
use prism_hal::{HardwareHal, LinuxHal, SimHal};
use prism_sdk::{default_ipc_socket_path, spawn_ipc_server};
use server::{build_router, AppState};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tracing::info;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RunMode {
    Hardware,
    Sim,
    Headless,
}

#[derive(Parser)]
#[command(name = "prismosd", version, about = "PrismOS firmware runtime daemon for Google Glass XE")]
struct Cli {
    /// Execution mode: hardware (Glass XE), sim (browser simulator), or headless (scripted tests)
    #[arg(long, value_enum, default_value_t = RunMode::Sim)]
    mode: RunMode,

    /// HTTP/WebSocket listen address
    #[arg(long, default_value = "0.0.0.0:8080")]
    listen: SocketAddr,

    /// Directory containing Lua SDK apps (each with manifest.toml + main.lua)
    #[arg(long, default_value = "apps")]
    apps_dir: PathBuf,

    /// Persistent data directory (settings, tokens, Wi-Fi profiles, app storage)
    #[arg(long, default_value = "sim-data")]
    data_dir: PathBuf,

    /// Explicit Unix socket path for native JSON-RPC IPC server
    #[arg(long)]
    ipc_socket: Option<PathBuf>,

    /// Script file to execute in --mode headless
    #[arg(long)]
    script: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    if matches!(cli.mode, RunMode::Headless) {
        let script = cli
            .script
            .ok_or_else(|| anyhow::anyhow!("--script <path> is required in --mode headless"))?;
        return headless::run_headless_script(&script, cli.apps_dir, cli.data_dir);
    }

    let sim_mode = matches!(cli.mode, RunMode::Sim);
    let (hal, sim_handle): (Box<dyn HardwareHal>, Option<SimHal>) = if sim_mode {
        let s = SimHal::new();
        (Box::new(s.clone()), Some(s))
    } else {
        (Box::new(LinuxHal::new(cli.data_dir.clone())), None)
    };

    let engine = PrismEngine::new(hal, cli.apps_dir.clone(), cli.data_dir.clone(), sim_mode);
    let effects = engine.lua.effects.clone();
    let hal_snap = engine.lua.hal_state.clone();
    let ipc_path = cli
        .ipc_socket
        .unwrap_or_else(|| default_ipc_socket_path(&cli.data_dir));
    let ipc_handle = spawn_ipc_server(ipc_path.clone(), effects, hal_snap)?;

    let (frame_tx, _) = broadcast::channel(8);
    let (status_tx, _) = broadcast::channel(16);
    let (audio_tx, _) = broadcast::channel(32);

    let state = AppState {
        engine: Arc::new(Mutex::new(engine)),
        sim_hal: sim_handle,
        frame_tx: frame_tx.clone(),
        status_tx: status_tx.clone(),
        audio_tx: audio_tx.clone(),
        sim_mode,
    };

    if !sim_mode {
        mdns::spawn_mdns_responder("prismos".into(), cli.listen.port());
    }

    // Background tick & frame broadcaster honoring dynamic thermal/idle FPS cap.
    let loop_engine = state.engine.clone();
    tokio::spawn(async move {
        let mut last_png_len = 0usize;
        let mut tick_count = 0u64;
        loop {
            let (audio_events, ipc_events, fps, png_opt, status_opt) = {
                let mut eng = loop_engine.lock().unwrap();
                let aud = eng.step();
                let evs = eng.take_ipc_events();
                let fps = eng.target_fps();
                let png = if frame_tx.receiver_count() > 0 && eng.hal.is_on() {
                    eng.hal.snapshot_png().ok()
                } else {
                    None
                };
                let st = if status_tx.receiver_count() > 0 && tick_count.is_multiple_of(3) {
                    Some(eng.status())
                } else {
                    None
                };
                (aud, evs, fps, png, st)
            };

            for a in audio_events {
                let _ = audio_tx.send(a);
            }
            for (ev, data) in ipc_events {
                ipc_handle.emit(&ev, data);
            }
            if let Some(p) = png_opt {
                last_png_len = p.len();
                let _ = frame_tx.send(p);
            }
            if let Some(s) = status_opt {
                let _ = status_tx.send(s);
            }
            tick_count += 1;
            let _ = last_png_len;

            let sleep_ms = match fps {
                0 => 200,
                1 => 250,
                10 => 100,
                _ => 66, // ~15Hz UI tick is silky and stays cool under OMAP4430 thermal limits
            };
            tokio::time::sleep(std::time::Duration::from_millis(sleep_ms)).await;
        }
    });

    let app = build_router(state);
    info!(
        mode = if sim_mode { "sim" } else { "hardware" },
        listen = %cli.listen,
        ipc = %ipc_path.display(),
        "PrismOS daemon started"
    );
    let listener = tokio::net::TcpListener::bind(cli.listen).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
