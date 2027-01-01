use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedToken {
    pub id: String,
    pub label: String,
    pub token_hash: String,
    pub created_ms: u64,
}

#[derive(Debug, Clone)]
pub struct PairingChallenge {
    pub pin: String,
    pub label: String,
    pub expires_ms: u64,
}

pub struct TokenStore {
    path: PathBuf,
    tokens: Vec<PairedToken>,
    pub active_pin: Option<PairingChallenge>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn hash_token(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn is_trusted_source(addr: IpAddr, sim_mode: bool) -> bool {
    if sim_mode || addr.is_loopback() {
        return true;
    }
    match addr {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            // USB RNDIS gadget link: 172.16.42.0/24 is physically tethered and trusted automatically.
            o[0] == 172 && o[1] == 16 && o[2] == 42
        }
        IpAddr::V6(_) => false,
    }
}

impl TokenStore {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("tokens.json");
        let tokens = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            tokens,
            active_pin: None,
        }
    }

    fn save(&self) {
        if let Some(p) = self.path.parent() {
            let _ = fs::create_dir_all(p);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.tokens) {
            let _ = fs::write(&self.path, json);
        }
    }

    pub fn list(&self) -> &[PairedToken] {
        &self.tokens
    }

    pub fn start_pairing(&mut self, label: String) -> PairingChallenge {
        let pin_num: u32 = rand::thread_rng().gen_range(100_000..=999_999);
        let challenge = PairingChallenge {
            pin: format!("{pin_num:06}"),
            label,
            expires_ms: now_ms() + 120_000,
        };
        self.active_pin = Some(challenge.clone());
        challenge
    }

    pub fn active_pin_if_valid(&mut self) -> Option<&PairingChallenge> {
        let expired = self
            .active_pin
            .as_ref()
            .map(|c| now_ms() > c.expires_ms)
            .unwrap_or(false);
        if expired {
            self.active_pin = None;
        }
        self.active_pin.as_ref()
    }

    pub fn verify_pin_and_issue(&mut self, pin: &str, client_label: Option<String>) -> Option<(String, PairedToken)> {
        let ch = self.active_pin_if_valid()?.clone();
        if ch.pin != pin.trim() {
            return None;
        }
        self.active_pin = None;
        let raw_token = format!("prism_{}", Uuid::new_v4().simple());
        let entry = PairedToken {
            id: Uuid::new_v4().to_string(),
            label: client_label.unwrap_or(ch.label),
            token_hash: hash_token(&raw_token),
            created_ms: now_ms(),
        };
        self.tokens.push(entry.clone());
        self.save();
        Some((raw_token, entry))
    }

    pub fn validate_bearer(&self, raw_token: &str) -> bool {
        let h = hash_token(raw_token);
        self.tokens.iter().any(|t| t.token_hash == h)
    }

    pub fn revoke(&mut self, id: &str) -> bool {
        let before = self.tokens.len();
        self.tokens.retain(|t| t.id != id);
        if self.tokens.len() != before {
            self.save();
            true
        } else {
            false
        }
    }
}
