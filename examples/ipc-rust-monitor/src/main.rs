use anyhow::{Context, Result};
use clap::Parser;
use serde_json::{json, Value};
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

#[derive(Parser)]
#[command(about = "Native Rust Unix-socket IPC example client for PrismOS")]
struct Args {
    /// Path to PrismOS Unix socket
    #[arg(long, default_value = "/run/prismos/ipc.sock")]
    socket: PathBuf,
    /// Number of metric updates to publish before exiting (0 = stream forever)
    #[arg(long, default_value_t = 1)]
    updates: usize,
}

async fn send_recv(
    w: &mut tokio::net::unix::OwnedWriteHalf,
    lines: &mut tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    id: u64,
    method: &str,
    params: Value,
) -> Result<Value> {
    let req = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    w.write_all(format!("{req}\n").as_bytes()).await?;
    w.flush().await?;
    let line = lines.next_line().await?.context("IPC socket closed")?;
    let val: Value = serde_json::from_str(&line)?;
    Ok(val)
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let stream = UnixStream::connect(&args.socket)
        .await
        .with_context(|| format!("failed to connect to {}", args.socket.display()))?;
    let (r, mut w) = stream.into_split();
    let mut lines = BufReader::new(r).lines();

    let reg = json!({ "jsonrpc": "2.0", "id": 1, "method": "sdk.register", "params": { "name": "rust-monitor" } });
    w.write_all(format!("{reg}\n").as_bytes()).await?;
    w.flush().await?;
    let reg_resp = lines.next_line().await?.context("IPC closed on register")?;
    println!("register: {reg_resp}");

    let sub = json!({ "jsonrpc": "2.0", "id": 2, "method": "events.subscribe", "params": {} });
    w.write_all(format!("{sub}\n").as_bytes()).await?;
    w.flush().await?;
    let _ = lines.next_line().await?;

    let mut id = 3u64;
    let mut count = 0usize;
    let mut series = vec![24.0f32, 28.0, 26.0, 31.0, 29.0];
    loop {
        let tel_resp = {
            let req = json!({ "jsonrpc": "2.0", "id": id, "method": "hal.telemetry", "params": {} });
            id += 1;
            w.write_all(format!("{req}\n").as_bytes()).await?;
            w.flush().await?;
            let line = lines.next_line().await?.context("IPC closed on telemetry")?;
            serde_json::from_str::<Value>(&line)?
        };
        let temp = tel_resp["result"]["telemetry"]["temp_c"].as_f64().unwrap_or(36.0) as f32;
        let bat = tel_resp["result"]["telemetry"]["battery_pct"].as_u64().unwrap_or(80);
        let mhz = tel_resp["result"]["telemetry"]["cpu_freq_mhz"].as_u64().unwrap_or(1200);
        series.push(temp);
        if series.len() > 14 {
            series.remove(0);
        }

        let card = json!({
            "card_id": "hw",
            "title": "Rust IPC Monitor",
            "spec": {
                "kind": "metric",
                "title": "RUST IPC MONITOR",
                "value": format!("{temp:.1}"),
                "unit": "C",
                "subtitle": format!("Battery {bat}%  •  CPU {mhz} MHz"),
                "footer": "Live via /run/prismos/ipc.sock",
                "accent": if temp >= 52.0 { "amber" } else { "green" },
                "sparkline": series
            }
        });
        let resp = send_recv(&mut w, &mut lines, id, "card.publish", card).await?;
        println!("published: {resp}");
        id += 1;
        count += 1;

        if args.updates > 0 && count >= args.updates {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }

    Ok(())
}
