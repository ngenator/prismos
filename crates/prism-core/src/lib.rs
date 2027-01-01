pub mod auth;
pub mod engine;
pub mod logs;

pub use auth::{is_trusted_source, PairedToken, PairingChallenge, TokenStore};
pub use engine::{ActiveView, EngineStatus, NotificationItem, PrismEngine, SystemSettings};
pub use logs::{LogEntry, LogHub};

#[cfg(test)]
mod tests {
    use super::*;
    use prism_hal::{Gesture, SimHal};
    use std::fs;
    use std::net::IpAddr;

    fn temp_root(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("prismos_core_test_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn timeline_navigation_and_thermal_fps() {
        let root = temp_root("timeline");
        let sim = SimHal::new();
        let sim_ctrl = sim.clone();
        let mut engine = PrismEngine::new(Box::new(sim), root.join("apps"), root.join("data"), true);
        assert_eq!(engine.target_fps(), 30);

        engine.push_notification("Ping".into(), "Hello Glass".into(), "test".into());
        engine.handle_gesture(Gesture::SwipeForward);
        assert_eq!(engine.view, ActiveView::Timeline { index: 1 });
        engine.handle_gesture(Gesture::SwipeDown);
        assert_eq!(engine.view, ActiveView::Timeline { index: 0 });
        engine.handle_gesture(Gesture::Tap);
        assert_eq!(engine.view, ActiveView::Launcher { selected: 0 });

        sim_ctrl.update_env(None, None, Some(58.0), None, None, None, None);
        assert_eq!(engine.target_fps(), 10);
        engine.sleep();
        assert_eq!(engine.target_fps(), 0);
        engine.wake();
        assert_eq!(engine.target_fps(), 10);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn auth_trusts_usb_and_pairs_wifi_via_pin() {
        let root = temp_root("auth");
        assert!(is_trusted_source("172.16.42.2".parse::<IpAddr>().unwrap(), false));
        assert!(!is_trusted_source("192.168.1.10".parse::<IpAddr>().unwrap(), false));
        assert!(is_trusted_source("192.168.1.10".parse::<IpAddr>().unwrap(), true));

        let mut store = TokenStore::load(&root);
        let ch = store.start_pairing("Phone".into());
        assert!(store.verify_pin_and_issue("000000", None).is_none());
        let (tok, _) = store.verify_pin_and_issue(&ch.pin, Some("Laptop".into())).unwrap();
        assert!(store.validate_bearer(&tok));
        assert!(!store.validate_bearer("wrong"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn crashed_app_recovers_on_tap() {
        let root = temp_root("recover");
        let sim = SimHal::new();
        let mut engine = PrismEngine::new(Box::new(sim), root.join("apps"), root.join("data"), true);
        engine
            .lua
            .install_app_files("bad", "id = \"bad\"\nname = \"Bad\"\n", "function on_render( oops")
            .unwrap();
        engine.launch_app("bad");
        engine.render_frame();
        assert!(matches!(
            engine.lua.app_summary("bad").unwrap().health,
            prism_sdk::AppHealth::Crashed { .. }
        ));
        fs::write(
            root.join("apps/bad/main.lua"),
            "function on_render() return prism.ui.card({ title = \"Good\", body = \"OK\" }) end",
        )
        .unwrap();
        engine.handle_gesture(Gesture::Tap);
        assert!(matches!(
            engine.lua.app_summary("bad").unwrap().health,
            prism_sdk::AppHealth::Ok
        ));
        let _ = fs::remove_dir_all(&root);
    }
}
