use anyhow::{Context, Result};
use prism_core::PrismEngine;
use prism_hal::{Gesture, SimHal};
use std::fs;
use std::path::Path;

/// Execute a headless automated test script line by line against `PrismEngine` + `SimHal`.
///
/// Supported directives:
/// - `gesture <name>`
/// - `launch <app_id>`
/// - `tick <ms>`
/// - `temp <celsius>`
/// - `battery <pct> [charging]`
/// - `notify <title> | <body>`
/// - `install_crash <app_id>` (installs broken Lua app to verify Crash Recovery Card)
/// - `reload <app_id>`
/// - `pair_start <label>`
/// - `assert_view <prefix>`
/// - `assert_fps <fps>`
/// - `assert_health <app_id> <ok|crashed|hung>`
/// - `snapshot <path.png>`
pub fn run_headless_script(
    script_path: &Path,
    apps_dir: std::path::PathBuf,
    data_dir: std::path::PathBuf,
) -> Result<()> {
    let raw = fs::read_to_string(script_path)
        .with_context(|| format!("reading headless script {}", script_path.display()))?;
    let sim = SimHal::new();
    let sim_ctrl = sim.clone();
    let mut engine = PrismEngine::new(Box::new(sim), apps_dir, data_dir, true);

    for (line_no, raw_line) in raw.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (cmd, arg) = match line.split_once(' ') {
            Some((c, a)) => (c, a.trim()),
            None => (line, ""),
        };
        match cmd {
            "gesture" => {
                let g = Gesture::parse_name(arg)
                    .with_context(|| format!("line {}: unknown gesture '{arg}'", line_no + 1))?;
                engine.handle_gesture(g);
                engine.render_frame();
            }
            "launch" => {
                engine.launch_app(arg);
                engine.render_frame();
            }
            "tick" => {
                let ms: u64 = arg.parse().unwrap_or(500);
                engine.sync_hal_snapshot();
                engine.lua.tick_all(ms);
                engine.drain_sdk_effects();
                engine.render_frame();
            }
            "temp" => {
                let t: f32 = arg.parse().with_context(|| format!("line {}: invalid temp", line_no + 1))?;
                sim_ctrl.update_env(None, None, Some(t), None, None, None, None);
                engine.step();
            }
            "battery" => {
                let mut parts = arg.split_whitespace();
                let pct: u8 = parts.next().unwrap_or("80").parse().unwrap_or(80);
                let charging = parts.next() == Some("charging");
                sim_ctrl.update_env(Some(pct), Some(charging), None, None, None, None, None);
                engine.step();
            }
            "notify" => {
                let (title, body) = arg.split_once('|').unwrap_or((arg, ""));
                engine.push_notification(title.trim().into(), body.trim().into(), "headless".into());
                engine.render_frame();
            }
            "install_crash" => {
                engine.lua.install_app_files(
                    arg,
                    &format!("id = \"{arg}\"\nname = \"Broken Test\"\n"),
                    "function on_render( syntax_error_here !!!",
                )?;
                engine.render_frame();
            }
            "fix_app" => {
                let path = engine.lua.apps_dir().join(arg).join("main.lua");
                fs::write(
                    path,
                    "function on_render() return prism.ui.card({ title = \"Recovered\", body = \"Hot-reloaded cleanly!\", accent = \"green\" }) end",
                )?;
            }
            "reload" => {
                engine.lua.reload_app(arg)?;
                engine.render_frame();
            }
            "pair_start" => {
                let ch = engine.tokens.start_pairing(arg.into());
                engine.render_frame();
                println!("pair_pin: {}", ch.pin);
            }
            "assert_view" => {
                let st = engine.status();
                if !st.view.starts_with(arg) {
                    anyhow::bail!("line {}: expected view starting with '{arg}', got '{}'", line_no + 1, st.view);
                }
            }
            "assert_fps" => {
                let expected: u32 = arg.parse()?;
                let actual = engine.target_fps();
                if actual != expected {
                    anyhow::bail!("line {}: expected fps {expected}, got {actual}", line_no + 1);
                }
            }
            "assert_health" => {
                let mut parts = arg.split_whitespace();
                let id = parts.next().unwrap_or("");
                let expected = parts.next().unwrap_or("ok");
                let summary = engine.lua.app_summary(id).with_context(|| format!("unknown app {id}"))?;
                let actual = match summary.health {
                    prism_sdk::AppHealth::Ok => "ok",
                    prism_sdk::AppHealth::Crashed { .. } => "crashed",
                    prism_sdk::AppHealth::Hung { .. } => "hung",
                    prism_sdk::AppHealth::Disabled => "disabled",
                };
                if actual != expected {
                    anyhow::bail!("line {}: expected app '{id}' health '{expected}', got '{actual}'", line_no + 1);
                }
            }
            "snapshot" => {
                let out = Path::new(arg);
                if let Some(parent) = out.parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(parent)?;
                    }
                }
                let png = engine.hal.snapshot_png()?;
                fs::write(out, &png)?;
                println!("snapshot: {} ({} bytes)", out.display(), png.len());
            }
            other => anyhow::bail!("line {}: unknown directive '{other}'", line_no + 1),
        }
    }
    println!("headless script PASSED: {}", script_path.display());
    Ok(())
}
