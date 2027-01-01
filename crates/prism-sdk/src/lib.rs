pub mod ipc;
pub mod lua_vm;
pub mod manifest;

pub use ipc::{default_ipc_socket_path, spawn_ipc_server, IpcEvent, IpcServerHandle};
pub use lua_vm::LuaRuntime;
pub use manifest::{AppHealth, AppManifest, AppSummary, EffectQueue, HalSnapshot, LiveCard, SdkEffect};

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("prismos_sdk_test_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn lua_app_render_storage_and_live_card() {
        let root = temp_dir("basic");
        let mut rt = LuaRuntime::new(root.join("apps"), root.join("storage"));
        rt.install_app_files(
            "hello",
            r#"
id = "hello"
name = "Hello"
version = "1.0.0"
entry = "main.lua"
"#,
            r#"
function on_load()
    prism.storage.set("count", 42)
    prism.cards.publish("status", prism.ui.metric({ title = "Hello", value = "42", unit = "pts" }))
end
function on_render()
    local c = prism.storage.get("count")
    local enc = prism.json.encode({ n = c })
    return prism.ui.card({ title = "Hello SDK", body = enc, accent = "cyan" })
end
"#,
        )
        .unwrap();

        let screen = rt.render_app("hello").unwrap();
        match screen {
            prism_gfx::ScreenSpec::Card { title, body, .. } => {
                assert_eq!(title, "Hello SDK");
                assert!(body.contains("42"));
            }
            other => panic!("unexpected screen: {other:?}"),
        }
        let effects = rt.effects.drain();
        assert!(effects.iter().any(|e| matches!(e, SdkEffect::PublishCard(_))));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lua_syntax_error_and_reload_recovery() {
        let root = temp_dir("crash");
        let mut rt = LuaRuntime::new(root.join("apps"), root.join("storage"));
        rt.install_app_files(
            "buggy",
            "id = \"buggy\"\nname = \"Buggy\"\n",
            "function on_render( broken syntax !!!",
        )
        .unwrap();
        assert!(matches!(
            rt.app_summary("buggy").unwrap().health,
            AppHealth::Crashed { .. }
        ));
        // Fix source and hot-reload.
        fs::write(
            root.join("apps/buggy/main.lua"),
            "function on_render() return prism.ui.card({ title = \"Fixed\", body = \"OK\" }) end",
        )
        .unwrap();
        let summary = rt.reload_app("buggy").unwrap();
        assert!(matches!(summary.health, AppHealth::Ok));
        assert!(rt.render_app("buggy").is_ok());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lua_infinite_loop_caught_by_hang_guard() {
        let root = temp_dir("hang");
        let mut rt = LuaRuntime::new(root.join("apps"), root.join("storage"));
        rt.install_app_files(
            "loop",
            "id = \"loop\"\nname = \"Loop\"\n",
            "function on_render() while true do end end",
        )
        .unwrap();
        let err = rt.render_app("loop").unwrap_err();
        assert!(matches!(err, AppHealth::Hung { .. }));
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn ipc_unix_socket_round_trip() {
        let root = temp_dir("ipc");
        let sock = root.join("ipc.sock");
        let effects = EffectQueue::default();
        let hal = std::sync::Arc::new(std::sync::Mutex::new(HalSnapshot::default()));
        let handle = spawn_ipc_server(sock.clone(), effects.clone(), hal).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;

        let stream = UnixStream::connect(&sock).await.unwrap();
        let (r, mut w) = stream.into_split();
        let mut lines = BufReader::new(r).lines();

        w.write_all(b"{\"id\":1,\"method\":\"sdk.register\",\"params\":{\"name\":\"tester\"}}\n")
            .await
            .unwrap();
        let r1: serde_json::Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(r1["result"]["ok"], true);

        w.write_all(b"{\"id\":2,\"method\":\"events.subscribe\"}\n")
            .await
            .unwrap();
        let _ = lines.next_line().await.unwrap().unwrap();

        w.write_all(
            b"{\"id\":3,\"method\":\"card.publish\",\"params\":{\"card_id\":\"m1\",\"title\":\"CPU\",\"spec\":{\"kind\":\"metric\",\"title\":\"CPU\",\"value\":\"12\",\"unit\":\"%\"}}}\n",
        )
        .await
        .unwrap();
        let r3: serde_json::Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(r3["result"]["card_id"], "tester:m1");

        handle.emit("gesture", serde_json::json!({ "gesture": "tap" }));
        let ev: serde_json::Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(ev["method"], "event.gesture");
        assert!(effects.drain().iter().any(|e| matches!(e, SdkEffect::PublishCard(_))));
        let _ = fs::remove_dir_all(&root);
    }
}
